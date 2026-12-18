package com.agentreact.android.core.audio

import android.content.Context
import android.media.AudioAttributes
import android.media.MediaPlayer
import android.media.PlaybackParams
import android.os.Build
import androidx.compose.runtime.staticCompositionLocalOf
import com.agentreact.android.core.network.PstnCallRecord
import com.agentreact.android.core.network.PstnCallReplayEvent
import com.agentreact.android.data.repository.PstnCallRepository
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File
import java.util.concurrent.atomic.AtomicLong

private val PLAYBACK_SPEED_STEPS = floatArrayOf(1.0f, 1.25f, 1.5f, 2.0f)
private const val MAX_CACHED_RECORDINGS = 20
private const val PROGRESS_TICK_MS = 160L

data class PstnPlaybackUiState(
    val activeCallId: String? = null,
    val isLoading: Boolean = false,
    val isPlaying: Boolean = false,
    val positionMs: Long = 0L,
    val durationMs: Long = 0L,
    val speed: Float = 1.0f,
    val error: String? = null,
)

data class PstnReplaySheetState(
    val visible: Boolean = false,
    val callId: String? = null,
    val isLoading: Boolean = false,
    val call: PstnCallRecord? = null,
    val events: List<PstnCallReplayEvent> = emptyList(),
    val error: String? = null,
)

/**
 * 全局单实例 PSTN 通话录音播放与时间轴回放控制器：
 * - 负责鉴权拉取 + 本地缓存目录复用（`cacheDir/pstn_recordings`），切换不同通话自动停止上一条；
 * - 支持进度条拖动、±5s 快进快退、点击对话时间轴任意一句直接跳转播放、以及 1.0x~2.0x 倍速；
 * - 维护 `threadId -> PstnCallRecord` 轻量缓存，支持 MQ 异步转码阶段（`processing`）自动轮询刷新至 `ready`。
 */
class PstnRecordingPlayerController(
    private val context: Context,
    private val repository: PstnCallRepository,
    private val scope: CoroutineScope,
) {
    private val cacheDir: File by lazy {
        File(context.cacheDir, "pstn_recordings").apply { mkdirs() }
    }
    private val lock = Any()
    private val playGen = AtomicLong(0L)
    private var mediaPlayer: MediaPlayer? = null
    private var loadedCallId: String? = null
    private var progressJob: Job? = null

    private val _playback = MutableStateFlow(PstnPlaybackUiState())
    val playback: StateFlow<PstnPlaybackUiState> = _playback.asStateFlow()

    private val _replay = MutableStateFlow(PstnReplaySheetState())
    val replay: StateFlow<PstnReplaySheetState> = _replay.asStateFlow()

    private val _callsByThread = MutableStateFlow<Map<String, PstnCallRecord>>(emptyMap())
    val callsByThread: StateFlow<Map<String, PstnCallRecord>> = _callsByThread.asStateFlow()

    private val threadFetchJobs = HashMap<String, Job>()

    fun ensureCallForThread(threadId: String, forceRefresh: Boolean = false) {
        val tid = threadId.trim()
        if (tid.isEmpty()) return
        val existing = _callsByThread.value[tid]
        if (!forceRefresh && existing != null && existing.recordingStatus != "processing") {
            return
        }
        if (threadFetchJobs[tid]?.isActive == true && !forceRefresh) return
        threadFetchJobs[tid]?.cancel()
        threadFetchJobs[tid] = scope.launch {
            var attempt = 0
            while (attempt < 6) {
                val fetched = runCatching { repository.fetchCallByThread(tid) }.getOrNull()
                if (fetched != null) {
                    _callsByThread.update { it + (tid to fetched) }
                    if (fetched.recordingStatus != "processing") {
                        break
                    }
                } else {
                    break
                }
                attempt += 1
                delay(3_000L)
            }
        }
    }

    fun openReplay(callId: String, seedRecord: PstnCallRecord? = null) {
        val cid = callId.trim()
        if (cid.isEmpty()) return
        _replay.value = PstnReplaySheetState(
            visible = true,
            callId = cid,
            isLoading = true,
            call = seedRecord,
        )
        scope.launch {
            try {
                val resp = repository.fetchCallReplay(cid)
                val updatedCall = resp.call
                updatedCall.threadId?.takeIf { it.isNotBlank() }?.let { tid ->
                    _callsByThread.update { it + (tid to updatedCall) }
                }
                _replay.update { cur ->
                    if (cur.callId == cid) {
                        cur.copy(
                            isLoading = false,
                            call = updatedCall,
                            events = resp.events,
                            error = null,
                        )
                    } else {
                        cur
                    }
                }
            } catch (err: CancellationException) {
                throw err
            } catch (err: Exception) {
                _replay.update { cur ->
                    if (cur.callId == cid) {
                        cur.copy(
                            isLoading = false,
                            error = err.message ?: "加载通话回放详情失败",
                        )
                    } else {
                        cur
                    }
                }
            }
        }
    }

    fun closeReplay() {
        _replay.update { it.copy(visible = false) }
    }

    fun togglePlay(callId: String, hintDurationMs: Long = 0L) {
        val cid = callId.trim()
        if (cid.isEmpty()) return
        val snap = _playback.value
        if (snap.activeCallId == cid && loadedCallId == cid && !snap.isLoading) {
            synchronized(lock) {
                val mp = mediaPlayer
                if (mp != null) {
                    if (mp.isPlaying) {
                        runCatching { mp.pause() }
                        val pos = runCatching { mp.currentPosition.toLong() }.getOrDefault(snap.positionMs)
                        stopProgressTicker()
                        _playback.update { it.copy(isPlaying = false, positionMs = pos) }
                    } else {
                        applySpeedLocked(mp, snap.speed)
                        runCatching { mp.start() }
                        _playback.update { it.copy(isPlaying = true, error = null) }
                        startProgressTicker()
                    }
                    return
                }
            }
        }
        loadAndPlay(callId = cid, seekToMs = 0L, hintDurationMs = hintDurationMs)
    }

    fun seekTo(callId: String, positionMs: Long, hintDurationMs: Long = 0L, autoPlay: Boolean = true) {
        val cid = callId.trim()
        if (cid.isEmpty()) return
        val safePos = positionMs.coerceAtLeast(0L)
        if (loadedCallId == cid && _playback.value.activeCallId == cid) {
            synchronized(lock) {
                val mp = mediaPlayer
                if (mp != null) {
                    val dur = runCatching { mp.duration.toLong() }.getOrDefault(_playback.value.durationMs)
                    val clamped = if (dur > 0L) safePos.coerceIn(0L, dur) else safePos
                    runCatching { mp.seekTo(clamped.toInt()) }
                    if (autoPlay && !mp.isPlaying) {
                        applySpeedLocked(mp, _playback.value.speed)
                        runCatching { mp.start() }
                        _playback.update { it.copy(isPlaying = true, positionMs = clamped, error = null) }
                        startProgressTicker()
                    } else {
                        _playback.update { it.copy(positionMs = clamped) }
                    }
                    return
                }
            }
        }
        loadAndPlay(callId = cid, seekToMs = safePos, hintDurationMs = hintDurationMs)
    }

    fun seekRelative(deltaMs: Long) {
        val snap = _playback.value
        val cid = snap.activeCallId ?: return
        seekTo(
            callId = cid,
            positionMs = (snap.positionMs + deltaMs).coerceAtLeast(0L),
            hintDurationMs = snap.durationMs,
            autoPlay = snap.isPlaying,
        )
    }

    fun cycleSpeed() {
        val cur = _playback.value.speed
        val nextIdx = (PLAYBACK_SPEED_STEPS.indexOfFirst { kotlin.math.abs(it - cur) < 0.05f } + 1)
            .let { if (it <= 0 || it >= PLAYBACK_SPEED_STEPS.size) 0 else it }
        val nextSpeed = PLAYBACK_SPEED_STEPS[nextIdx]
        synchronized(lock) {
            mediaPlayer?.let { mp -> applySpeedLocked(mp, nextSpeed) }
        }
        _playback.update { it.copy(speed = nextSpeed) }
    }

    fun pause() {
        synchronized(lock) {
            val mp = mediaPlayer
            if (mp != null && runCatching { mp.isPlaying }.getOrDefault(false)) {
                runCatching { mp.pause() }
                val pos = runCatching { mp.currentPosition.toLong() }.getOrDefault(_playback.value.positionMs)
                stopProgressTicker()
                _playback.update { it.copy(isPlaying = false, positionMs = pos) }
            }
        }
    }

    fun stop() {
        playGen.incrementAndGet()
        stopProgressTicker()
        scope.launch(Dispatchers.IO) {
            synchronized(lock) { releaseLocked() }
        }
        _playback.update {
            PstnPlaybackUiState(speed = it.speed)
        }
    }

    fun clearError() {
        _playback.update { it.copy(error = null) }
    }

    fun clearSessionCaches() {
        stop()
        _replay.value = PstnReplaySheetState()
        _callsByThread.value = emptyMap()
        threadFetchJobs.values.forEach { it.cancel() }
        threadFetchJobs.clear()
    }

    fun release() {
        clearSessionCaches()
    }

    private fun loadAndPlay(callId: String, seekToMs: Long, hintDurationMs: Long) {
        val gen = playGen.incrementAndGet()
        stopProgressTicker()
        _playback.update { cur ->
            cur.copy(
                activeCallId = callId,
                isLoading = true,
                isPlaying = false,
                positionMs = seekToMs,
                durationMs = if (hintDurationMs > 0L) hintDurationMs else cur.durationMs,
                error = null,
            )
        }

        scope.launch {
            try {
                val audioFile = withContext(Dispatchers.IO) {
                    resolveOrDownloadCachedFile(callId)
                }
                if (playGen.get() != gen) return@launch

                val speed = _playback.value.speed
                val durationMs = withContext(Dispatchers.IO) {
                    synchronized(lock) { releaseLocked() }
                    if (playGen.get() != gen) return@withContext -1L
                    var created: MediaPlayer? = null
                    executePrepareWithCleanup(
                        onReleasePlayer = { created?.release() },
                        onDeleteCorruptCache = { audioFile.delete() },
                    ) {
                        val mp = MediaPlayer().also { created = it }.apply {
                            setAudioAttributes(
                                AudioAttributes.Builder()
                                    .setUsage(AudioAttributes.USAGE_MEDIA)
                                    .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
                                    .build(),
                            )
                            setDataSource(audioFile.absolutePath)
                            setOnCompletionListener {
                                if (playGen.get() == gen) {
                                    scope.launch {
                                        stopProgressTicker()
                                        val finalDur = _playback.value.durationMs
                                        _playback.update {
                                            it.copy(isPlaying = false, positionMs = finalDur)
                                        }
                                    }
                                }
                            }
                            setOnErrorListener { _, what, extra ->
                                if (playGen.get() == gen) {
                                    scope.launch {
                                        stopProgressTicker()
                                        withContext(Dispatchers.IO) {
                                            synchronized(lock) { releaseLocked() }
                                            runCatching { audioFile.delete() }
                                        }
                                        _playback.update {
                                            it.copy(
                                                isLoading = false,
                                                isPlaying = false,
                                                error = "录音播放失败（$what/$extra），已清理异常缓存，请重试",
                                            )
                                        }
                                    }
                                }
                                true
                            }
                            prepare()
                        }
                        val dur = mp.duration.toLong().coerceAtLeast(hintDurationMs)
                        if (seekToMs > 0L) {
                            val clamped = if (dur > 0L) seekToMs.coerceIn(0L, dur) else seekToMs
                            runCatching { mp.seekTo(clamped.toInt()) }
                        }
                        applySpeedLocked(mp, speed)
                        val attached = synchronized(lock) {
                            if (playGen.get() == gen) {
                                mediaPlayer = mp
                                loadedCallId = callId
                                created = null
                                mp.start()
                                true
                            } else {
                                false
                            }
                        }
                        if (!attached) {
                            runCatching { mp.release() }
                            -1L
                        } else {
                            dur
                        }
                    }
                }
                if (durationMs < 0L || playGen.get() != gen) return@launch
                _playback.update {
                    it.copy(
                        activeCallId = callId,
                        isLoading = false,
                        isPlaying = true,
                        positionMs = seekToMs.coerceIn(0L, durationMs.coerceAtLeast(seekToMs)),
                        durationMs = durationMs,
                        error = null,
                    )
                }
                startProgressTicker()
            } catch (err: CancellationException) {
                throw err
            } catch (err: Exception) {
                if (playGen.get() == gen) {
                    _playback.update {
                        it.copy(
                            isLoading = false,
                            isPlaying = false,
                            error = err.message ?: "无法播放通话录音",
                        )
                    }
                }
            }
        }
    }

    private suspend fun resolveOrDownloadCachedFile(callId: String): File {
        val safeName = callId.filter { it.isLetterOrDigit() || it == '_' || it == '-' }.ifBlank { "call" }
        for (ext in listOf("m4a", "wav", "mp3", "ogg")) {
            val cached = File(cacheDir, "$safeName.$ext")
            if (cached.isFile && cached.length() > 64L) {
                cached.setLastModified(System.currentTimeMillis())
                return cached
            }
        }
        val (bytes, mediaType) = repository.downloadCallRecording(callId)
        val ext = when {
            mediaType.contains("wav", ignoreCase = true) -> "wav"
            mediaType.contains("ogg", ignoreCase = true) -> "ogg"
            mediaType.contains("mpeg", ignoreCase = true) || mediaType.contains("mp3", ignoreCase = true) -> "mp3"
            else -> "m4a"
        }
        val target = File(cacheDir, "$safeName.$ext")
        val part = File(cacheDir, "$safeName.$ext.part")
        part.writeBytes(bytes)
        if (!part.renameTo(target)) {
            target.writeBytes(bytes)
            part.delete()
        }
        pruneOldCacheFiles()
        return target
    }

    private fun pruneOldCacheFiles() {
        val files = cacheDir.listFiles()?.filter { it.isFile && !it.name.endsWith(".part") } ?: return
        if (files.size <= MAX_CACHED_RECORDINGS) return
        files.sortedByDescending { it.lastModified() }
            .drop(MAX_CACHED_RECORDINGS)
            .forEach { runCatching { it.delete() } }
    }

    private fun applySpeedLocked(mp: MediaPlayer, speed: Float) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
            runCatching {
                val params: PlaybackParams = mp.playbackParams
                params.speed = speed
                mp.playbackParams = params
            }
        }
    }

    private fun startProgressTicker() {
        progressJob?.cancel()
        progressJob = scope.launch {
            while (true) {
                val pos = synchronized(lock) {
                    val mp = mediaPlayer
                    if (mp != null && runCatching { mp.isPlaying }.getOrDefault(false)) {
                        runCatching { mp.currentPosition.toLong() }.getOrNull()
                    } else {
                        null
                    }
                }
                if (pos == null) break
                _playback.update { it.copy(positionMs = pos) }
                delay(PROGRESS_TICK_MS)
            }
        }
    }

    private fun stopProgressTicker() {
        progressJob?.cancel()
        progressJob = null
    }

    private fun releaseLocked() {
        loadedCallId = null
        mediaPlayer?.let { mp ->
            runCatching {
                if (mp.isPlaying) mp.stop()
            }
            runCatching { mp.reset() }
            runCatching { mp.release() }
        }
        mediaPlayer = null
    }
}

val LocalPstnPlayback = staticCompositionLocalOf<PstnRecordingPlayerController?> { null }

internal inline fun <T> executePrepareWithCleanup(
    onReleasePlayer: () -> Unit,
    onDeleteCorruptCache: () -> Unit,
    block: () -> T,
): T = try {
    block()
} catch (err: CancellationException) {
    runCatching { onReleasePlayer() }
    throw err
} catch (err: Throwable) {
    runCatching { onReleasePlayer() }
    runCatching { onDeleteCorruptCache() }
    throw err
}

fun formatRecordingClock(ms: Long): String {
    val totalSecs = (ms / 1000L).coerceAtLeast(0L)
    val mins = totalSecs / 60L
    val secs = totalSecs % 60L
    return "%02d:%02d".format(mins, secs)
}

fun formatPlaybackSpeed(speed: Float): String = when {
    kotlin.math.abs(speed - 1.25f) < 0.05f -> "1.25x"
    kotlin.math.abs(speed - 1.5f) < 0.05f -> "1.5x"
    kotlin.math.abs(speed - 2.0f) < 0.05f -> "2.0x"
    else -> "1.0x"
}
