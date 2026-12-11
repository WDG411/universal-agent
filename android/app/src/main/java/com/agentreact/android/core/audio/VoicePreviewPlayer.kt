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

/**
 * 音色试听专用播放器（走正常媒体通道 USAGE_MEDIA，文件写入与 prepare 均在 IO 线程执行）。
 */
class VoicePreviewPlayer(private val context: Context) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val lock = Any()
    private val playGen = AtomicLong(0L)
    private var mediaPlayer: MediaPlayer? = null
    private var activeTempFile: File? = null

    fun play(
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
                        // 先判断代际再 stop()，否则 stop() 自增 playGen 会导致回调永远不触发。
                        val isCurrent = playGen.get() == gen
                        stop()
                        if (isCurrent) onFinished()
                    }
                    setOnErrorListener { _, what, extra ->
                        val isCurrent = playGen.get() == gen
                        stop()
                        if (isCurrent) onError("试听播放失败（$what/$extra）")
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
                val isCurrent = playGen.get() == gen
                tempFile.delete()
                stop()
                if (isCurrent) onError("试听启动失败：${err.message}")
            }
        }
    }

    fun stop() {
        playGen.incrementAndGet()
        synchronized(lock) { releaseLocked() }
    }

    fun release() {
        stop()
        scope.cancel()
    }

    private fun releaseLocked() {
        runCatching { mediaPlayer?.stop() }
        runCatching { mediaPlayer?.release() }
        mediaPlayer = null
        activeTempFile?.delete()
        activeTempFile = null
    }
}
