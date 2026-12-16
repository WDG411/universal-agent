package com.agentreact.android.voice

import android.util.Log
import com.agentreact.android.core.audio.AudioRoute
import com.twilio.audioswitch.AudioDevice
import io.livekit.android.audio.AudioSwitchHandler
import io.livekit.android.room.Room
import io.livekit.android.room.track.RemoteAudioTrack
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlin.math.abs
import kotlin.math.sqrt

private const val TAG = "LiveKitAudioHelpers"
private const val SPEECH_RMS_NORM_INT16 = 8_000f
private const val SPEECH_RMS_NORM_FLOAT = 0.25f
private val IS_LITTLE_ENDIAN = ByteOrder.nativeOrder() == ByteOrder.LITTLE_ENDIAN

internal fun preferredLiveKitDevicesFor(route: AudioRoute): List<Class<out AudioDevice>> = when (route) {
    AudioRoute.SPEAKER -> listOf(
        AudioDevice.Speakerphone::class.java,
        AudioDevice.WiredHeadset::class.java,
        AudioDevice.BluetoothHeadset::class.java,
        AudioDevice.Earpiece::class.java,
    )
    AudioRoute.EARPIECE -> listOf(
        AudioDevice.Earpiece::class.java,
        AudioDevice.WiredHeadset::class.java,
        AudioDevice.BluetoothHeadset::class.java,
        AudioDevice.Speakerphone::class.java,
    )
    AudioRoute.BLUETOOTH -> listOf(
        AudioDevice.BluetoothHeadset::class.java,
        AudioDevice.WiredHeadset::class.java,
        AudioDevice.Speakerphone::class.java,
        AudioDevice.Earpiece::class.java,
    )
}

internal fun applyLiveKitAudioRoute(targetRoom: Room?, route: AudioRoute) {
    val handler = targetRoom?.audioHandler as? AudioSwitchHandler ?: return
    runCatching {
        handler.preferredDeviceList = preferredLiveKitDevicesFor(route)
        val available = handler.availableAudioDevices
        val targetDevice = when (route) {
            AudioRoute.SPEAKER -> available.firstOrNull { it is AudioDevice.Speakerphone }
            AudioRoute.EARPIECE -> available.firstOrNull { it is AudioDevice.Earpiece }
                ?: available.firstOrNull { it is AudioDevice.WiredHeadset }
            AudioRoute.BLUETOOTH -> available.firstOrNull { it is AudioDevice.BluetoothHeadset }
        }
        if (targetDevice != null) {
            handler.selectDevice(targetDevice)
        }
    }.onFailure { err ->
        Log.w(TAG, "Failed to apply LiveKit audio route $route: ${err.message}", err)
    }
}

internal fun applyLiveKitRemoteAudioVolume(targetRoom: Room?, volume: Float) {
    val currentRoom = targetRoom ?: return
    val clamped = volume.coerceIn(0f, 1f).toDouble()
    currentRoom.remoteParticipants.values.forEach { participant ->
        participant.audioTrackPublications.forEach { (_, track) ->
            val audioTrack = track as? RemoteAudioTrack
            if (audioTrack != null) {
                runCatching { audioTrack.setVolume(clamped) }
            }
        }
    }
}

private fun readNativeShort(buffer: ByteBuffer, byteOffset: Int): Short {
    return if (IS_LITTLE_ENDIAN) {
        val lo = buffer.get(byteOffset).toInt() and 0xFF
        val hi = buffer.get(byteOffset + 1).toInt()
        ((hi shl 8) or lo).toShort()
    } else {
        val hi = buffer.get(byteOffset).toInt()
        val lo = buffer.get(byteOffset + 1).toInt() and 0xFF
        ((hi shl 8) or lo).toShort()
    }
}

private fun readNativeFloat(buffer: ByteBuffer, byteOffset: Int): Float {
    val bits = if (IS_LITTLE_ENDIAN) {
        (buffer.get(byteOffset).toInt() and 0xFF) or
            ((buffer.get(byteOffset + 1).toInt() and 0xFF) shl 8) or
            ((buffer.get(byteOffset + 2).toInt() and 0xFF) shl 16) or
            ((buffer.get(byteOffset + 3).toInt() and 0xFF) shl 24)
    } else {
        ((buffer.get(byteOffset).toInt() and 0xFF) shl 24) or
            ((buffer.get(byteOffset + 1).toInt() and 0xFF) shl 16) or
            ((buffer.get(byteOffset + 2).toInt() and 0xFF) shl 8) or
            (buffer.get(byteOffset + 3).toInt() and 0xFF)
    }
    return java.lang.Float.intBitsToFloat(bits)
}

internal fun computeLiveKitNormalizedRms(buffer: ByteBuffer, numFrames: Int): Float {
    val basePos = buffer.position()
    val remaining = buffer.remaining()
    if (remaining <= 0) return 0f

    return when {
        remaining >= numFrames * Float.SIZE_BYTES -> {
            val count = minOf(numFrames, remaining / Float.SIZE_BYTES)
            if (count <= 0) return 0f
            var sumSq = 0.0
            var maxAbs = 0f
            var byteOffset = basePos
            for (i in 0 until count) {
                val sample = readNativeFloat(buffer, byteOffset)
                byteOffset += Float.SIZE_BYTES
                val a = abs(sample)
                if (a > maxAbs) maxAbs = a
                sumSq += sample * sample
            }
            val rms = sqrt(sumSq / count).toFloat()
            val divisor = if (maxAbs > 1.5f) SPEECH_RMS_NORM_INT16 else SPEECH_RMS_NORM_FLOAT
            (rms / divisor).coerceIn(0f, 1f)
        }
        remaining >= numFrames * Short.SIZE_BYTES -> {
            val count = minOf(numFrames, remaining / Short.SIZE_BYTES)
            if (count <= 0) return 0f
            var sumSq = 0.0
            var byteOffset = basePos
            for (i in 0 until count) {
                val sample = readNativeShort(buffer, byteOffset).toFloat()
                byteOffset += Short.SIZE_BYTES
                sumSq += sample * sample
            }
            val rms = sqrt(sumSq / count).toFloat()
            (rms / SPEECH_RMS_NORM_INT16).coerceIn(0f, 1f)
        }
        else -> 0f
    }
}
