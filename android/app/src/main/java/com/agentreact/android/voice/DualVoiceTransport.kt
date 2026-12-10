package com.agentreact.android.voice

import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.VoiceTransportMode
import java.util.concurrent.atomic.AtomicBoolean

/**
 * 双协议语音传输层路由器（LiveKit WebRTC + WebSocket 自动回退）：
 * - [VoiceTransportMode.WS]：直接走既有 [wsTransport]（100% 向后兼容）；
 * - [VoiceTransportMode.WEBRTC]：强制走 [webRtcTransport]；
 * - [VoiceTransportMode.AUTO]：优先尝试 [webRtcTransport]，若建连前失败（如服务端未启用或弱网 ICE 不可达），
 *   自动静默回退至 [wsTransport] 且不中断通话流程。
 */
class DualVoiceTransport(
    private val webRtcTransport: VoiceTransport,
    private val wsTransport: VoiceTransport,
) : VoiceTransport {
    @Volatile
    private var activeDelegate: VoiceTransport = wsTransport

    private val closed = AtomicBoolean(true)

    override fun prefersNativeAudio(prefs: AppPreferences): Boolean = when (prefs.voiceTransportMode) {
        VoiceTransportMode.WS -> false
        VoiceTransportMode.WEBRTC, VoiceTransportMode.AUTO -> true
    }

    override fun connect(
        threadId: String,
        prefs: AppPreferences,
        onEvent: (VoiceTransportEvent) -> Unit,
    ) {
        close()
        closed.set(false)

        when (prefs.voiceTransportMode) {
            VoiceTransportMode.WS -> {
                connectWs(threadId, prefs, onEvent)
            }
            VoiceTransportMode.WEBRTC -> {
                activeDelegate = webRtcTransport
                webRtcTransport.connect(threadId, prefs, onEvent)
            }
            VoiceTransportMode.AUTO -> {
                activeDelegate = webRtcTransport
                val connected = AtomicBoolean(false)
                val fellBack = AtomicBoolean(false)

                webRtcTransport.connect(threadId, prefs) { event ->
                    if (closed.get() || fellBack.get()) return@connect
                    when (event) {
                        is VoiceTransportEvent.Connected -> {
                            connected.set(true)
                            onEvent(event)
                        }
                        is VoiceTransportEvent.Error -> {
                            if (!connected.get() && fellBack.compareAndSet(false, true)) {
                                runCatching { webRtcTransport.close() }
                                connectWs(threadId, prefs, onEvent)
                            } else {
                                onEvent(event)
                            }
                        }
                        is VoiceTransportEvent.Done -> {
                            if (connected.get()) {
                                onEvent(event)
                            }
                        }
                        else -> onEvent(event)
                    }
                }
            }
        }
    }

    private fun connectWs(
        threadId: String,
        prefs: AppPreferences,
        onEvent: (VoiceTransportEvent) -> Unit,
    ) {
        if (closed.get()) return
        activeDelegate = wsTransport
        onEvent(VoiceTransportEvent.TransportModeChanged(label = "WS", managesNativeAudio = false))
        wsTransport.connect(threadId, prefs, onEvent)
    }

    override fun updateSessionConfig(prefs: AppPreferences) {
        activeDelegate.updateSessionConfig(prefs)
    }

    override fun setMuted(muted: Boolean) {
        activeDelegate.setMuted(muted)
    }

    override fun sendPcmFrame(pcmBytes: ByteArray) {
        activeDelegate.sendPcmFrame(pcmBytes)
    }

    override fun commitSpeech() {
        activeDelegate.commitSpeech()
    }

    override fun sendTextTurn(text: String) {
        activeDelegate.sendTextTurn(text)
    }

    override fun sendInterrupt() {
        activeDelegate.sendInterrupt()
    }

    override fun close() {
        closed.set(true)
        runCatching { webRtcTransport.close() }
        runCatching { wsTransport.close() }
    }
}
