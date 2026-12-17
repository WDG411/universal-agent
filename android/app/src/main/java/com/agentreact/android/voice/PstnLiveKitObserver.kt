package com.agentreact.android.voice

import android.content.Context
import android.util.Log
import io.livekit.android.AudioOptions
import io.livekit.android.LiveKit
import io.livekit.android.LiveKitOverrides
import io.livekit.android.RoomOptions
import io.livekit.android.audio.NoAudioHandler
import io.livekit.android.events.RoomEvent
import io.livekit.android.events.collect
import io.livekit.android.room.Room
import io.livekit.android.room.participant.AudioPresets
import io.livekit.android.room.participant.AudioTrackPublishDefaults
import io.livekit.android.room.track.DataPublishReliability
import io.livekit.android.room.track.LocalAudioTrackOptions
import io.livekit.android.room.track.RemoteAudioTrack
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancelChildren
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.JsonObject
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicReference

/**
 * 三方代打电话 LiveKit 实时旁听与 App 内人工接管传输层（屏蔽底层电话通道细节，兼容蓝牙中继与后续 USB 4G VoLTE 模组）：
 * - 默认开启实时旁听（`monitorAudioEnabled = true`），可随时一键静音或恢复远端双方原声；
 * - 点击「我来接管」时统一保持服务端电话通道不断连（`release_sco = false`），直接开启当前手机 LiveKit 麦克风实时对讲；
 * - 交回 AI 时自动关闭麦克风，零重连、无缝衔接。
 */
class PstnLiveKitObserver(
    private val appContext: Context,
) : PstnObserverTransport {
    companion object {
        private const val TAG = "PstnLiveKitObserver"
    }

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val cleanupScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val closedByUser = AtomicBoolean(true)
    private val roomRef = AtomicReference<Room?>(null)
    private val pendingCleanupJob = AtomicReference<Job?>(null)
    private val lifecycleLock = Any()

    @Volatile
    private var monitorAudioEnabled: Boolean = true

    @Volatile
    private var takeoverActive: Boolean = false

    @Volatile
    private var remoteVolume: Double = 1.0

    @Volatile
    private var callback: ((PstnObserverEvent) -> Unit)? = null

    private var connectJob: Job? = null
    private var eventsJob: Job? = null
    private var outboundJob: Job? = null
    private var outboundChannel: Channel<JsonObject>? = null

    override fun connect(
        livekitUrl: String,
        token: String,
        driverKind: String,
        initialListenAudio: Boolean,
        onEvent: (PstnObserverEvent) -> Unit,
    ) {
        closeInternal()
        closedByUser.set(false)
        monitorAudioEnabled = initialListenAudio
        takeoverActive = false
        remoteVolume = if (monitorAudioEnabled) 1.0 else 0.0
        callback = onEvent

        val outChan = Channel<JsonObject>(Channel.BUFFERED)
        outboundChannel = outChan

        connectJob = scope.launch {
            pendingCleanupJob.getAndSet(null)?.join()
            if (closedByUser.get()) return@launch
            var createdRoom: Room? = null
            try {
                val roomOptions = RoomOptions(
                    audioTrackCaptureDefaults = LocalAudioTrackOptions(
                        noiseSuppression = true,
                        echoCancellation = true,
                        autoGainControl = true,
                        highPassFilter = true,
                        typingNoiseDetection = true,
                    ),
                    audioTrackPublishDefaults = AudioTrackPublishDefaults(
                        audioBitrate = AudioPresets.SPEECH.maxBitrate,
                        dtx = false,
                        red = true,
                    ),
                )
                val overrides = LiveKitOverrides(
                    audioOptions = AudioOptions(
                        audioHandler = NoAudioHandler(),
                    ),
                )
                val lkRoom = LiveKit.create(
                    appContext = appContext,
                    options = roomOptions,
                    overrides = overrides,
                )
                createdRoom = lkRoom
                val replaced = roomRef.getAndSet(lkRoom)
                if (replaced != null && replaced !== lkRoom) {
                    runCatching { replaced.disconnect() }
                    runCatching { replaced.release() }
                }
                if (closedByUser.get()) {
                    cleanupRoom(lkRoom)
                    return@launch
                }

                eventsJob = scope.launch {
                    lkRoom.events.collect { event ->
                        handleRoomEvent(lkRoom, event)
                    }
                }

                lkRoom.connect(url = livekitUrl, token = token)
                if (closedByUser.get()) {
                    cleanupRoom(lkRoom)
                    return@launch
                }

                applyAllRemoteVolumes(lkRoom, remoteVolume)
                startOutboundLoop(lkRoom, outChan)
                callback?.invoke(PstnObserverEvent.Connected)
            } catch (err: CancellationException) {
                withContext(NonCancellable) { cleanupRoom(createdRoom) }
                throw err
            } catch (err: Exception) {
                cleanupRoom(createdRoom)
                if (closedByUser.get()) return@launch
                callback?.invoke(
                    PstnObserverEvent.Disconnected(
                        err.message?.takeIf { it.isNotBlank() } ?: "连接外呼监看房间失败",
                    ),
                )
            }
        }
    }

    override fun sendTakeover(active: Boolean, releaseSco: Boolean) {
        publishJson(PstnCallSignalingParser.encodeTakeover(active, releaseSco))
        setTakeoverAudioActive(active)
    }

    override fun sendDtmf(digits: String) {
        publishJson(PstnCallSignalingParser.encodeDtmf(digits))
    }

    override fun sendWhisper(text: String, speakNow: Boolean) {
        publishJson(PstnCallSignalingParser.encodeWhisper(text, speakNow))
    }

    override fun sendHangup(reason: String) {
        publishJson(PstnCallSignalingParser.encodeHangup(reason))
    }

    override fun setMonitorAudioEnabled(enabled: Boolean) {
        monitorAudioEnabled = enabled
        val effectiveVol = if (enabled || takeoverActive) 1.0 else 0.0
        remoteVolume = effectiveVol
        roomRef.get()?.let { applyAllRemoteVolumes(it, effectiveVol) }
    }

    override fun setTakeoverAudioActive(active: Boolean) {
        takeoverActive = active
        if (active) {
            monitorAudioEnabled = true
        }
        val room = roomRef.get() ?: return
        val vol = if (active || monitorAudioEnabled) 1.0 else 0.0
        remoteVolume = vol
        applyAllRemoteVolumes(room, vol)
        scope.launch {
            runCatching { room.localParticipant.setMicrophoneEnabled(active) }
        }
    }

    override fun close() {
        closeInternal()
    }

    private fun startOutboundLoop(lkRoom: Room, channel: Channel<JsonObject>) {
        outboundJob?.cancel()
        outboundJob = scope.launch {
            for (payload in channel) {
                if (closedByUser.get() || lkRoom !== roomRef.get()) break
                val bytes = payload.toString().toByteArray(Charsets.UTF_8)
                runCatching {
                    lkRoom.localParticipant.publishData(
                        data = bytes,
                        reliability = DataPublishReliability.RELIABLE,
                    )
                }.onFailure { err ->
                    if (err is CancellationException) throw err
                    Log.w(TAG, "Failed to send PSTN DataChannel command: ${err.message}")
                }
            }
        }
    }

    private fun handleRoomEvent(lkRoom: Room, event: RoomEvent) {
        if (lkRoom !== roomRef.get() || closedByUser.get()) return
        when (event) {
            is RoomEvent.DataReceived -> {
                val raw = runCatching { event.data.toString(Charsets.UTF_8) }.getOrNull() ?: return
                val parsed = PstnCallSignalingParser.decodeDownstream(raw) ?: return
                callback?.invoke(parsed)
            }
            is RoomEvent.TrackSubscribed -> {
                val audio = event.track as? RemoteAudioTrack ?: return
                runCatching { audio.setVolume(remoteVolume) }
            }
            is RoomEvent.Disconnected -> {
                if (!closedByUser.get()) {
                    callback?.invoke(PstnObserverEvent.Disconnected("监看房间连接已断开"))
                }
            }
            else -> Unit
        }
    }

    private fun applyAllRemoteVolumes(lkRoom: Room, vol: Double) {
        lkRoom.remoteParticipants.values.forEach { p ->
            p.audioTrackPublications.forEach { (_, track) ->
                val audio = track as? RemoteAudioTrack
                if (audio != null) {
                    runCatching { audio.setVolume(vol) }
                }
            }
        }
    }

    private fun publishJson(payload: JsonObject) {
        outboundChannel?.trySend(payload)
    }

    private fun cleanupRoom(target: Room? = null) {
        val toRelease = if (target != null) {
            if (roomRef.compareAndSet(target, null)) target else null
        } else {
            roomRef.getAndSet(null)
        } ?: return
        synchronized(lifecycleLock) {
            val prev = pendingCleanupJob.getAndSet(null)
            pendingCleanupJob.set(
                cleanupScope.launch {
                    prev?.join()
                    runCatching { toRelease.disconnect() }
                    runCatching { toRelease.release() }
                },
            )
        }
    }

    private fun closeInternal() = synchronized(lifecycleLock) {
        closedByUser.set(true)
        outboundChannel?.close()
        outboundChannel = null
        outboundJob?.cancel()
        outboundJob = null
        connectJob?.cancel()
        connectJob = null
        eventsJob?.cancel()
        eventsJob = null
        scope.coroutineContext.cancelChildren()
        val toRelease = roomRef.getAndSet(null)
        if (toRelease != null) {
            val prev = pendingCleanupJob.getAndSet(null)
            pendingCleanupJob.set(
                cleanupScope.launch {
                    prev?.join()
                    runCatching { toRelease.disconnect() }
                    runCatching { toRelease.release() }
                },
            )
        }
    }
}
