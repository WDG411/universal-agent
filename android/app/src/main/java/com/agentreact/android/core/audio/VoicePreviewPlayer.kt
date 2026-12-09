package com.agentreact.android.core.audio

import android.content.Context
import android.media.AudioAttributes
import android.media.MediaPlayer
import java.io.File

/**
 * 音色试听专用播放器（走正常媒体通道 USAGE_MEDIA，不进入通话听筒模式）。
 */
class VoicePreviewPlayer(private val context: Context) {
    private var mediaPlayer: MediaPlayer? = null
    private var activeTempFile: File? = null

    fun play(
        bytes: ByteArray,
        mediaType: String,
        onFinished: () -> Unit,
        onError: (String) -> Unit,
    ) {
        stop()
        val ext = if (mediaType.contains("wav", ignoreCase = true)) "wav" else "mp3"
        val tempFile = runCatching {
            File.createTempFile("voice_preview_", ".$ext", context.cacheDir).apply {
                writeBytes(bytes)
            }
        }.getOrElse { err ->
            onError("试听缓存写入失败：${err.message}")
            return
        }
        activeTempFile = tempFile

        runCatching {
            val player = MediaPlayer().apply {
                setAudioAttributes(
                    AudioAttributes.Builder()
                        .setUsage(AudioAttributes.USAGE_MEDIA)
                        .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
                        .build()
                )
                setDataSource(tempFile.absolutePath)
                setOnCompletionListener {
                    stop()
                    onFinished()
                }
                setOnErrorListener { _, what, extra ->
                    stop()
                    onError("试听播放失败（$what/$extra）")
                    true
                }
                prepare()
                start()
            }
            mediaPlayer = player
        }.onFailure { err ->
            stop()
            onError("试听启动失败：${err.message}")
        }
    }

    fun stop() {
        runCatching {
            mediaPlayer?.stop()
        }
        runCatching {
            mediaPlayer?.release()
        }
        mediaPlayer = null
        activeTempFile?.delete()
        activeTempFile = null
    }
}
