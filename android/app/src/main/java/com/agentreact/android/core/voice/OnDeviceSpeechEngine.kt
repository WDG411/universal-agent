package com.agentreact.android.core.voice

import java.io.File

/**
 * 检测客户端是否已链接官方 `sherpa-onnx` Android AAR 原生推理引擎（离线 SenseVoice 与流式 Zipformer）。
 */
object OnDeviceSpeechRuntime {
    val isLinked: Boolean by lazy {
        runCatching {
            Class.forName("com.k2fsa.sherpa.onnx.OfflineRecognizer")
            Class.forName("com.k2fsa.sherpa.onnx.OnlineRecognizer")
            true
        }.getOrDefault(false)
    }
}

/**
 * 端侧 ASR 可用目录快照（TTS 固定走服务端 GPU，不再支持端侧 TTS）。
 */
data class OnDeviceAsrReadiness(
    val runtimeLinked: Boolean,
    val senseVoiceDir: File?,
    val zipformerDir: File?,
) {
    val senseVoiceReady: Boolean get() = runtimeLinked && senseVoiceDir != null
    val zipformerReady: Boolean get() = runtimeLinked && zipformerDir != null
}

fun resolveOnDeviceAsrReadiness(
    modelManager: LocalVoiceModelManager,
): OnDeviceAsrReadiness {
    if (!OnDeviceSpeechRuntime.isLinked) {
        return OnDeviceAsrReadiness(
            runtimeLinked = false,
            senseVoiceDir = null,
            zipformerDir = null,
        )
    }
    return OnDeviceAsrReadiness(
        runtimeLinked = true,
        senseVoiceDir = modelManager.resolveReadySenseVoiceDir(),
        zipformerDir = modelManager.resolveReadyZipformerDir(),
    )
}
