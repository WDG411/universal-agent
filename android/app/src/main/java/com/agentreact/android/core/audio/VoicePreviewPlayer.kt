package com.agentreact.android.core.audio

import android.content.Context
import android.media.AudioAttributes
import android.media.MediaPlayer
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import java.io.File
import java.util.concurrent.atomic.AtomicLong

interface VoicePreviewAudioPlayer {
    fun play(
        bytes: ByteArray,
        mediaType: String,
        onFinished: () -> Unit,
        onError: (String) -> Unit,
    )
    fun stop()
    fun release()
}

/**
 * 音色试听专用播放器（走正常媒体通道 USAGE_MEDIA，文件写入、prepare 与释放均在 IO 线程执行）。
 */
class VoicePreviewPlayer(private val context: Context) : VoicePreviewAudioPlayer {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val lock = Any()
    private val playGen = AtomicLong(0L)
    private var mediaPlayer: MediaPlayer? = null
    private var activeTempFile: File? = null

    override fun play(
        bytes: ByteArray,
        mediaType: String,
        onFinished: () -> Unit,
        onError: (String) -> Unit,
    ) {
        val gen = playGen.incrementAndGet()
        scope.launch {
            synchronized(lock) { releaseLocked() }
            if (playGen.get() != gen) return@launch

            val ext = if (mediaType.contains("wav", ignoreCase = true)) "wav" else "mp3"
            val tempFile = runCatching {
                File.createTempFile("voice_preview_", ".$ext", context.cacheDir).apply {
                    writeBytes(bytes)
                }
            }.getOrElse { err ->
                if (playGen.get() == gen) onError("试听缓存写入失败：${err.message}")
                return@launch
            }

            if (playGen.get() != gen) {
                tempFile.delete()
                return@launch
            }

            var createdPlayer: MediaPlayer? = null
            runCatching {
                val player = MediaPlayer().also { createdPlayer = it }.apply {
                    setAudioAttributes(
                        AudioAttributes.Builder()
                            .setUsage(AudioAttributes.USAGE_MEDIA)
                            .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
                            .build()
                    )
                    setDataSource(tempFile.absolutePath)
                    setOnCompletionListener {
                        // 仅当代际仍匹配时原子推进代际并切回 IO 线程释放，防止旧回调误杀新播放。
                        if (playGen.compareAndSet(gen, gen + 1)) {
                            scope.launch {
                                synchronized(lock) {
                                    if (playGen.get() == gen + 1) {
                                        releaseLocked()
                                    }
                                }
                            }
                            onFinished()
                        }
                    }
                    setOnErrorListener { _, what, extra ->
                        if (playGen.compareAndSet(gen, gen + 1)) {
                            scope.launch {
                                synchronized(lock) {
                                    if (playGen.get() == gen + 1) {
                                        releaseLocked()
                                    }
                                }
                            }
                            onError("试听播放失败（$what/$extra）")
                        }
                        true
                    }
                    prepare()
                }
                val started = synchronized(lock) {
                    if (playGen.get() == gen) {
                        activeTempFile = tempFile
                        mediaPlayer = player
                        createdPlayer = null
                        player.start()
                        true
                    } else {
                        false
                    }
                }
                if (!started) {
                    createdPlayer = null
                    runCatching { player.release() }
                    tempFile.delete()
                }
            }.onFailure { err ->
                runCatching { createdPlayer?.release() }
                tempFile.delete()
                if (playGen.compareAndSet(gen, gen + 1)) {
                    synchronized(lock) {
                        if (playGen.get() == gen + 1) {
                            releaseLocked()
                        }
                    }
                    onError("试听启动失败：${err.message}")
                }
            }
        }
    }

    override fun stop() {
        val stopGen = playGen.incrementAndGet()
        scope.launch {
            synchronized(lock) {
                if (playGen.get() == stopGen) {
                    releaseLocked()
                }
            }
        }
    }

    override fun release() {
        playGen.incrementAndGet()
        scope.cancel()
        synchronized(lock) { releaseLocked() }
    }

    private fun releaseLocked() {
        runCatching { mediaPlayer?.stop() }
        runCatching { mediaPlayer?.release() }
        mediaPlayer = null
        activeTempFile?.delete()
        activeTempFile = null
    }
}
