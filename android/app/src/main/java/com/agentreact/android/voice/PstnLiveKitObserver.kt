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
 * 三方代打电话 LiveKit 监看与接管传输层（兼顾同机防 SCO 抢占与备用机远程接管）：
 * - 使用 [NoAudioHandler]，严禁强制切换 `AudioManager.MODE_IN_COMMUNICATION` 或启动 `AudioSwitch`；
 * - 同机蓝牙模式（`bluez_hfp` 且未开启远程控制）：默认静音且关闭本地麦克风，接管时由 G15 释放 SCO 交还系统通话；
 * - 实时旁听开关（`setMonitorAudioEnabled`）：随时一键开启/静音远端双方原声；
 * - 备用机远程控制模式（`remoteControlMode = true`）：默认开启旁听，接管时发送 `release_sco = false` 保持备用机蓝牙不断连，直接开启主力机 LiveKit 麦克风经房间混入通话下行。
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
    private var currentDriverKind: String = "bluez_hfp"

    @Volatile
    private var monitorAudioEnabled: Boolean = false

    @Volatile
    private var remoteControlEnabled: Boolean = false

    @Volatile
    private var takeoverActive: Boolean = false

    @Volatile
    private var remoteVolume: Double = 0.0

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
        remoteControlMode: Boolean,
        onEvent: (PstnObserverEvent) -> Unit,
    ) {
        closeInternal()
        closedByUser.set(false)
        currentDriverKind = driverKind
        remoteControlEnabled = remoteControlMode || driverKind != "bluez_hfp"
        monitorAudioEnabled = initialListenAudio || remoteControlEnabled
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
        setTakeoverAudioActive(active, keepScoAttached = !releaseSco)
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
        val effectiveVol = if (enabled || (takeoverActive && shouldUseLiveKitMic())) 1.0 else 0.0
        remoteVolume = effectiveVol
        roomRef.get()?.let { applyAllRemoteVolumes(it, effectiveVol) }
    }

    override fun setRemoteControlMode(enabled: Boolean) {
        remoteControlEnabled = enabled || currentDriverKind != "bluez_hfp"
        val room = roomRef.get() ?: return
        if (takeoverActive) {
            val useMic = shouldUseLiveKitMic()
            val vol = if (useMic || monitorAudioEnabled) 1.0 else 0.0
            remoteVolume = vol
            applyAllRemoteVolumes(room, vol)
            scope.launch {
                runCatching { room.localParticipant.setMicrophoneEnabled(useMic) }
            }
        }
    }

    override fun setTakeoverAudioActive(active: Boolean, keepScoAttached: Boolean) {
        takeoverActive = active
        val room = roomRef.get() ?: return
        val useLiveKitMic = keepScoAttached || shouldUseLiveKitMic()
        if (!useLiveKitMic) {
            // 同机蓝牙模式：接管时由 G15 释放 SCO 交给系统通话，App 静音并关闭 LiveKit 麦克风防回音/抢麦；
            // 交回 AI 后恢复用户设定的实时旁听音量。
            val vol = if (active) 0.0 else if (monitorAudioEnabled) 1.0 else 0.0
            remoteVolume = vol
            applyAllRemoteVolumes(room, vol)
            scope.launch {
                runCatching { room.localParticipant.setMicrophoneEnabled(false) }
            }
            return
        }
        // 备用机远程控制或非蓝牙驱动：接管时强制开启旁听并打开主力机 LiveKit 麦克风，交回 AI 时关闭麦克风。
        if (active) {
            monitorAudioEnabled = true
        }
        val vol = if (active || monitorAudioEnabled) 1.0 else 0.0
        remoteVolume = vol
        applyAllRemoteVolumes(room, vol)
        scope.launch {
            runCatching { room.localParticipant.setMicrophoneEnabled(active) }
        }
    }

    private fun shouldUseLiveKitMic(): Boolean =
        remoteControlEnabled || currentDriverKind != "bluez_hfp"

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
