package com.agentreact.android.voice

import com.agentreact.android.core.audio.AudioRoute
import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.VoiceTransportMode
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicReference

/**
 * 双协议语音传输层路由器（LiveKit WebRTC + WebSocket 自动回退）：
 * - [VoiceTransportMode.WS]：直接走既有 [wsTransport]（100% 向后兼容）；
 * - [VoiceTransportMode.WEBRTC]：强制走 [webRtcTransport]；
 * - [VoiceTransportMode.AUTO]：若用户显式开启端侧 TTS（`preferLocalTts`），自动路由至 [wsTransport]
 *   以避免本地 AudioTrack 与 LiveKit AudioSwitchHandler 争抢音频路由；否则优先尝试 [webRtcTransport]，
 *   若建连前失败或超过 [connectTimeoutMs] 仍未连通，自动静默回退至 [wsTransport] 且不中断通话流程。
 */
class DualVoiceTransport(
    private val webRtcTransport: VoiceTransport,
    private val wsTransport: VoiceTransport,
    private val connectTimeoutMs: Long = DEFAULT_CONNECT_TIMEOUT_MS,
    dispatcher: CoroutineDispatcher = Dispatchers.Default,
) : VoiceTransport {

    private enum class ConnectState { PENDING, CONNECTED, FALLBACK }

    companion object {
        const val DEFAULT_CONNECT_TIMEOUT_MS = 5_000L
    }

    private val scope = CoroutineScope(SupervisorJob() + dispatcher)

    @Volatile
    private var activeDelegate: VoiceTransport = wsTransport

    @Volatile
    private var connectTimeoutJob: Job? = null

    private val closed = AtomicBoolean(true)

    private fun shouldRouteToWs(prefs: AppPreferences): Boolean =
        prefs.voiceTransportMode == VoiceTransportMode.WS ||
            (prefs.voiceTransportMode == VoiceTransportMode.AUTO && prefs.preferLocalTts)

    override fun prefersNativeAudio(prefs: AppPreferences): Boolean = !shouldRouteToWs(prefs)

    override fun connect(
        threadId: String,
        prefs: AppPreferences,
        onEvent: (VoiceTransportEvent) -> Unit,
    ) {
        close()
        closed.set(false)

        when {
            shouldRouteToWs(prefs) -> {
                connectWs(threadId, prefs, onEvent)
            }
            prefs.voiceTransportMode == VoiceTransportMode.WEBRTC -> {
                activeDelegate = webRtcTransport
                webRtcTransport.connect(threadId, prefs, onEvent)
            }
            else -> {
                activeDelegate = webRtcTransport
                val connectState = AtomicReference(ConnectState.PENDING)

                fun fallbackToWs() {
                    if (closed.get()) return
                    if (connectState.compareAndSet(ConnectState.PENDING, ConnectState.FALLBACK)) {
                        connectTimeoutJob?.cancel()
                        connectTimeoutJob = null
                        runCatching { webRtcTransport.close() }
                        connectWs(threadId, prefs, onEvent)
                    }
                }

                if (connectTimeoutMs > 0L) {
                    connectTimeoutJob = scope.launch {
                        delay(connectTimeoutMs)
                        fallbackToWs()
                    }
                }

                webRtcTransport.connect(threadId, prefs) { event ->
                    if (closed.get() || connectState.get() == ConnectState.FALLBACK) return@connect
                    when (event) {
                        is VoiceTransportEvent.Connected -> {
                            if (connectState.compareAndSet(ConnectState.PENDING, ConnectState.CONNECTED)) {
                                connectTimeoutJob?.cancel()
                                connectTimeoutJob = null
                                onEvent(event)
                            }
                        }
                        is VoiceTransportEvent.Error -> {
                            when (connectState.get()) {
                                ConnectState.PENDING -> fallbackToWs()
                                ConnectState.CONNECTED -> onEvent(event)
                                else -> Unit
                            }
                        }
                        is VoiceTransportEvent.Done -> {
                            if (connectState.get() == ConnectState.CONNECTED) {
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

    override fun setAudioRoute(route: AudioRoute) {
        activeDelegate.setAudioRoute(route)
    }

    override fun setRemoteAudioVolume(volume: Float) {
        activeDelegate.setRemoteAudioVolume(volume)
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
        connectTimeoutJob?.cancel()
        connectTimeoutJob = null
        runCatching { webRtcTransport.close() }
        runCatching { wsTransport.close() }
    }
}
