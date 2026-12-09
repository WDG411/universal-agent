package com.agentreact.android.voice

import com.agentreact.android.core.network.VoiceBargeInResponse
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.flow

/**
 * 二期 WebRTC（LiveKit Android SDK / libwebrtc）传输层占位实现：
 * 后端部署 LiveKit Server + Python Voice Worker 后，在此接入 Room 音频轨双向推流与 DataChannel 字幕/打断事件，
 * 上层 VoiceCallController 与 FlClash 风格 Compose UI 无需任何结构修改。
 */
class WebRtcVoiceTransport : VoiceTransport {

    override val transportLabel: String = "WebRTC (LiveKit)"

    override fun streamTurn(request: VoiceTurnRequest): Flow<VoiceTransportEvent> = flow {
        emit(
            VoiceTransportEvent.Error(
                "WebRTC 房间服务尚未接入（二期将接入 LiveKit SFU + Python Worker），请先在设置中切换回 HTTP/2 SSE 模式"
            )
        )
        emit(VoiceTransportEvent.Done)
    }

    override suspend fun evaluateBargeIn(
        asrModelId: String,
        wavBytes: ByteArray,
        speakingContext: String,
    ): VoiceBargeInResponse {
        return VoiceBargeInResponse(action = "ignore", text = "", reason = "webrtc_not_ready")
    }

    override fun cancelActiveTurn() = Unit
}
