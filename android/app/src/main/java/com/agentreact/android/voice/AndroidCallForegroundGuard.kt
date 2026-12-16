package com.agentreact.android.voice

import android.content.Context
import com.agentreact.android.core.audio.VoiceCallForegroundService

/**
 * Android 前台保活服务适配器（实现 [CallForegroundGuard]，保持 voice -> core 单向依赖）。
 */
class AndroidCallForegroundGuard(private val context: Context) : CallForegroundGuard {
    override fun start() {
        runCatching { VoiceCallForegroundService.start(context) }
    }

    override fun stop() {
        runCatching { VoiceCallForegroundService.stop(context) }
    }
}
