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
import io.livekit.android.room.track.DataPublishReliability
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
 * 三方代打电话 LiveKit 监看与接管传输层（防同机蓝牙 SCO 抢占）：
 * - 使用 [NoAudioHandler]，严禁切换 `AudioManager.MODE_IN_COMMUNICATION` 或启动 `AudioSwitch`；
 * - 在 `bluez_hfp` 模式下保持本地麦克风关闭且远端音轨静音（`0.0`），避免抢占手机蜂窝蓝牙 SCO 通话或产生双声道回音；
 * - 仅在远程模式（如 `usb_modem` / `mock`）下允许旁听远端音轨并在人工接管时开启本地麦克风。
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
        onEvent: (PstnObserverEvent) -> Unit,
    ) {
        closeInternal()
        closedByUser.set(false)
        currentDriverKind = driverKind
        remoteVolume = if (driverKind == "bluez_hfp") 0.0 else 1.0
        callback = onEvent

        val outChan = Channel<JsonObject>(Channel.BUFFERED)
        outboundChannel = outChan

        connectJob = scope.launch {
            pendingCleanupJob.getAndSet(null)?.join()
            if (closedByUser.get()) return@launch
            var createdRoom: Room? = null
            try {
                val overrides = LiveKitOverrides(
                    audioOptions = AudioOptions(
                        audioHandler = NoAudioHandler(),
                    ),
                )
                val lkRoom = LiveKit.create(
                    appContext = appContext,
                    options = RoomOptions(),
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

    override fun sendTakeover(active: Boolean) {
        publishJson(PstnCallSignalingParser.encodeTakeover(active))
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

    override fun setTakeoverAudioActive(active: Boolean) {
        val room = roomRef.get() ?: return
        if (currentDriverKind == "bluez_hfp") {
            // 同机蓝牙方案：接管时由 G15 释放 SCO，手机原生系统接管通话，App 保持静默不抢麦克风。
            remoteVolume = 0.0
            applyAllRemoteVolumes(room, 0.0)
            return
        }
        remoteVolume = 1.0
        applyAllRemoteVolumes(room, 1.0)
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
