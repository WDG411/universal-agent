package com.agentreact.android.ui.voice

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Forward5
import androidx.compose.material.icons.rounded.GraphicEq
import androidx.compose.material.icons.rounded.Pause
import androidx.compose.material.icons.rounded.Person
import androidx.compose.material.icons.rounded.PhoneInTalk
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.Replay5
import androidx.compose.material.icons.rounded.SmartToy
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledIconButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.IconButtonDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Slider
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentreact.android.core.audio.PstnPlaybackUiState
import com.agentreact.android.core.audio.PstnRecordingPlayerController
import com.agentreact.android.core.audio.formatPlaybackSpeed
import com.agentreact.android.core.audio.formatRecordingClock
import com.agentreact.android.core.network.PstnCallReplayEvent
import com.agentreact.android.ui.theme.AppMessageHost
import com.agentreact.android.ui.theme.AppMonoTypography
import com.agentreact.android.ui.theme.FlInnerShape
import com.agentreact.android.ui.theme.FlPillShape
import com.agentreact.android.ui.theme.FlTagPill
import com.agentreact.android.ui.theme.FlTonalCard
import com.agentreact.android.ui.theme.LocalAppFeedback
import com.agentreact.android.ui.theme.LocalSemanticColors
import com.agentreact.android.voice.PstnCallStateReducer

/**
 * 录音 + 双端字幕时间轴联动回放抽屉（参考 Muse / 小豆通话复盘体验）：
 * - 顶部呈现联系人、状态标签与沟通目标摘要；
 * - 中部按时间戳顺序展示对方发言、AI 分身回复及机主耳语/按键事件，播放时自动高亮并柔和滚动；
 * - 点击任意一句对话气泡直接 `seekTo(offsetMs)` 跳到对应时间点开听；
 * - 底部吸附播放控制条（进度条、-5s / 播放暂停 / +5s、倍速切换）。
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun PstnCallReplaySheet(
    controller: PstnRecordingPlayerController,
) {
    val replay by controller.replay.collectAsState()
    if (!replay.visible) return

    val playback by controller.playback.collectAsState()
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    val listState = rememberLazyListState()
    val call = replay.call
    val callId = replay.callId.orEmpty()

    val isThisActive = playback.activeCallId == callId && callId.isNotBlank()
    val hasRecording = call?.recordingStatus == "ready"
    val isProcessing = call?.recordingStatus == "processing"

    val displayEvents = remember(replay.events) {
        replay.events.filter { ev ->
            ev.eventType != "state_change" || ev.content.isNotBlank()
        }
    }

    val activeEventIndex = remember(displayEvents, isThisActive, playback.positionMs) {
        if (!isThisActive || displayEvents.isEmpty()) {
            -1
        } else {
            val pos = playback.positionMs
            var idx = -1
            for (i in displayEvents.indices) {
                val ev = displayEvents[i]
                if ((ev.eventType == "remote_asr" || ev.eventType == "ai_utterance") &&
                    ev.offsetMs <= pos + 350L
                ) {
                    idx = i
                }
            }
            idx
        }
    }

    LaunchedEffect(activeEventIndex, playback.isPlaying) {
        if (playback.isPlaying && activeEventIndex >= 0 && activeEventIndex < displayEvents.size) {
            runCatching { listState.animateScrollToItem(activeEventIndex) }
        }
    }

    ModalBottomSheet(
        onDismissRequest = controller::closeReplay,
        sheetState = sheetState,
        containerColor = LocalSemanticColors.current.cardSurface,
        shape = RoundedCornerShape(topStart = 28.dp, topEnd = 28.dp),
    ) {
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .fillMaxHeight(0.88f)
                .navigationBarsPadding(),
        ) {
            Column(
                modifier = Modifier.fillMaxSize(),
            ) {
            // 顶部标题栏
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 20.dp, vertical = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Surface(
                    shape = CircleShape,
                    color = MaterialTheme.colorScheme.primaryContainer,
                    modifier = Modifier.size(38.dp),
                ) {
                    Box(contentAlignment = Alignment.Center) {
                        Icon(
                            imageVector = Icons.Rounded.PhoneInTalk,
                            contentDescription = null,
                            tint = MaterialTheme.colorScheme.onPrimaryContainer,
                            modifier = Modifier.size(19.dp),
                        )
                    }
                }
                Spacer(modifier = Modifier.width(10.dp))
                Column(modifier = Modifier.weight(1f)) {
                    val title = call?.let {
                        it.contactName.ifBlank { it.phoneNumber }
                    }?.ifBlank { "通话回放" } ?: "通话回放"
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        Text(
                            text = title,
                            style = MaterialTheme.typography.titleMedium,
                            fontWeight = FontWeight.Bold,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        if (call != null) {
                            val durSecs = ((call.recordingDurationMs.takeIf { it > 0L } ?: call.durationMs) / 1000L)
                            FlTagPill(
                                text = if (call.status == "failed") "未接通" else "通话 ${durSecs}s",
                                highlight = call.status != "failed",
                            )
                        }
                    }
                    if (call != null) {
                        val reason = PstnCallStateReducer.humanizeEndReason(call.endReason)
                        val sub = buildString {
                            if (call.contactName.isNotBlank() && call.phoneNumber.isNotBlank()) {
                                append(call.phoneNumber)
                                append(" · ")
                            }
                            append(reason.ifBlank { "共 ${call.turnCount} 条对话" })
                        }
                        Text(
                            text = sub,
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
                IconButton(
                    onClick = controller::closeReplay,
                    modifier = Modifier.size(32.dp),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.Close,
                        contentDescription = "关闭回放",
                        modifier = Modifier.size(18.dp),
                    )
                }
            }

            if (call != null && call.objective.isNotBlank()) {
                FlTonalCard(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 20.dp, vertical = 8.dp),
                    contentPadding = PaddingValues(horizontal = 12.dp, vertical = 9.dp),
                ) {
                    Text(
                        text = "本次代打目标：${call.objective}",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }

            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f))

            // 中部：同步双端字幕时间轴
            Box(
                modifier = Modifier
                    .weight(1f)
                    .fillMaxWidth(),
            ) {
                when {
                    replay.isLoading -> {
                        CircularProgressIndicator(modifier = Modifier.align(Alignment.Center))
                    }
                    !replay.error.isNullOrBlank() -> {
                        Text(
                            text = replay.error ?: "加载失败",
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.error,
                            modifier = Modifier
                                .align(Alignment.Center)
                                .padding(24.dp),
                        )
                    }
                    displayEvents.isEmpty() -> {
                        Column(
                            modifier = Modifier
                                .align(Alignment.Center)
                                .padding(24.dp),
                            horizontalAlignment = Alignment.CenterHorizontally,
                            verticalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            Icon(
                                imageVector = Icons.Rounded.GraphicEq,
                                contentDescription = null,
                                tint = MaterialTheme.colorScheme.primary.copy(alpha = 0.5f),
                                modifier = Modifier.size(34.dp),
                            )
                            Text(
                                text = "本次通话暂无分句字幕记录",
                                style = MaterialTheme.typography.bodyMedium,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    }
                    else -> {
                        LazyColumn(
                            state = listState,
                            modifier = Modifier.fillMaxWidth(),
                            contentPadding = PaddingValues(horizontal = 16.dp, vertical = 12.dp),
                            verticalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            if (hasRecording) {
                                item(key = "hint_seek") {
                                    Text(
                                        text = "点击任意对话气泡即可跳转至对应原声位置",
                                        style = MaterialTheme.typography.labelSmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                        modifier = Modifier.padding(bottom = 2.dp),
                                    )
                                }
                            }
                            itemsIndexed(
                                items = displayEvents,
                                key = { index, ev -> "${ev.seq}_$index" },
                            ) { index, event ->
                                ReplayTimelineRow(
                                    event = event,
                                    remoteLabel = call?.contactName?.ifBlank { "对方" } ?: "对方",
                                    highlighted = index == activeEventIndex,
                                    seekEnabled = hasRecording && callId.isNotBlank(),
                                    onSeek = {
                                        val dur = call?.recordingDurationMs?.takeIf { it > 0L }
                                            ?: call?.durationMs
                                            ?: 0L
                                        controller.seekTo(
                                            callId = callId,
                                            positionMs = event.offsetMs,
                                            hintDurationMs = dur,
                                            autoPlay = true,
                                        )
                                    },
                                )
                            }
                        }
                    }
                }
            }

            // 底部吸附播放控制栏
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f))
            ReplayDockedPlayerBar(
                callId = callId,
                hasRecording = hasRecording,
                isProcessing = isProcessing,
                hintDurationMs = (call?.recordingDurationMs?.takeIf { it > 0L } ?: call?.durationMs ?: 0L),
                playback = playback,
                onTogglePlay = {
                    val dur = call?.recordingDurationMs?.takeIf { it > 0L } ?: call?.durationMs ?: 0L
                    controller.togglePlay(callId, dur)
                },
                onSeekTo = { targetMs ->
                    val dur = call?.recordingDurationMs?.takeIf { it > 0L } ?: call?.durationMs ?: 0L
                    controller.seekTo(callId, targetMs, dur, autoPlay = true)
                },
                onSeekRelative = controller::seekRelative,
                onCycleSpeed = controller::cycleSpeed,
            )
            }

            val appFeedback = LocalAppFeedback.current
            if (appFeedback != null) {
                AppMessageHost(
                    controller = appFeedback,
                    applySystemBarPadding = false,
                    modifier = Modifier.align(Alignment.TopCenter),
                )
            }
        }
    }
}

@Composable
private fun ReplayTimelineRow(
    event: PstnCallReplayEvent,
    remoteLabel: String,
    highlighted: Boolean,
    seekEnabled: Boolean,
    onSeek: () -> Unit,
) {
    val isDialogue = event.eventType == "remote_asr" || event.eventType == "ai_utterance"
    if (!isDialogue) {
        val label = when (event.eventType) {
            "whisper_hint" -> "机主耳语：${event.content}"
            "dtmf" -> "发送分机按键：${event.content}"
            "takeover" -> event.content
            else -> event.content
        }
        if (label.isBlank()) return
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.Center,
        ) {
            Surface(
                shape = FlPillShape,
                color = MaterialTheme.colorScheme.surfaceContainerHigh,
                modifier = if (seekEnabled) Modifier.clip(FlPillShape).clickable(onClick = onSeek) else Modifier,
            ) {
                Text(
                    text = "${formatRecordingClock(event.offsetMs)} · $label",
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(horizontal = 10.dp, vertical = 4.dp),
                )
            }
        }
        return
    }

    val isAi = event.speaker == "ai" || event.eventType == "ai_utterance"
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = if (isAi) Arrangement.End else Arrangement.Start,
    ) {
        Surface(
            shape = RoundedCornerShape(
                topStart = 16.dp,
                topEnd = 16.dp,
                bottomStart = if (isAi) 16.dp else 4.dp,
                bottomEnd = if (isAi) 4.dp else 16.dp,
            ),
            color = when {
                highlighted -> MaterialTheme.colorScheme.primaryContainer
                isAi -> MaterialTheme.colorScheme.primaryContainer.copy(alpha = 0.55f)
                else -> MaterialTheme.colorScheme.surfaceContainerHigh
            },
            border = if (highlighted) {
                BorderStroke(1.4.dp, MaterialTheme.colorScheme.primary)
            } else {
                BorderStroke(0.6.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.4f))
            },
            modifier = Modifier
                .widthIn(max = 310.dp)
                .clip(FlInnerShape)
                .then(if (seekEnabled) Modifier.clickable(onClick = onSeek) else Modifier),
        ) {
            Column(
                modifier = Modifier.padding(horizontal = 12.dp, vertical = 9.dp),
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(5.dp),
                ) {
                    Icon(
                        imageVector = if (isAi) Icons.Rounded.SmartToy else Icons.Rounded.Person,
                        contentDescription = null,
                        tint = MaterialTheme.colorScheme.primary,
                        modifier = Modifier.size(13.dp),
                    )
                    Text(
                        text = if (isAi) "AI 分身" else remoteLabel,
                        style = MaterialTheme.typography.labelSmall,
                        fontWeight = FontWeight.SemiBold,
                        color = MaterialTheme.colorScheme.primary,
                    )
                    Spacer(modifier = Modifier.weight(1f))
                    Text(
                        text = formatRecordingClock(event.offsetMs),
                        style = AppMonoTypography.monoSmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                Text(
                    text = event.content,
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurface,
                )
            }
        }
    }
}

@Composable
private fun ReplayDockedPlayerBar(
    callId: String,
    hasRecording: Boolean,
    isProcessing: Boolean,
    hintDurationMs: Long,
    playback: PstnPlaybackUiState,
    onTogglePlay: () -> Unit,
    onSeekTo: (Long) -> Unit,
    onSeekRelative: (Long) -> Unit,
    onCycleSpeed: () -> Unit,
) {
    val isThisActive = playback.activeCallId == callId && callId.isNotBlank()
    val isPlayingThis = isThisActive && playback.isPlaying
    val isLoadingThis = isThisActive && playback.isLoading
    val totalMs = when {
        isThisActive && playback.durationMs > 0L -> playback.durationMs
        hintDurationMs > 0L -> hintDurationMs
        else -> 1L
    }
    val livePosMs = if (isThisActive) playback.positionMs.coerceIn(0L, totalMs) else 0L

    var dragging by remember(callId) { mutableStateOf(false) }
    var dragRatio by remember(callId) { mutableFloatStateOf(0f) }
    val sliderRatio = if (dragging) dragRatio else (livePosMs.toFloat() / totalMs.toFloat()).coerceIn(0f, 1f)
    val displayPosMs = if (dragging) (dragRatio * totalMs).toLong() else livePosMs

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 20.dp, vertical = 10.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        if (!hasRecording) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.Center,
            ) {
                if (isProcessing) {
                    CircularProgressIndicator(modifier = Modifier.size(16.dp), strokeWidth = 2.dp)
                    Spacer(modifier = Modifier.width(8.dp))
                    Text(
                        text = "录音正在后台转码归档，稍后即可播放原声",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                } else {
                    Text(
                        text = "该通电话未保存原声录音（未接通或历史旧记录）",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
            return
        }

        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = formatRecordingClock(displayPosMs),
                style = AppMonoTypography.monoSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Slider(
                value = sliderRatio,
                onValueChange = { v ->
                    dragging = true
                    dragRatio = v
                },
                onValueChangeFinished = {
                    val target = (dragRatio * totalMs).toLong()
                    dragging = false
                    onSeekTo(target)
                },
                modifier = Modifier
                    .weight(1f)
                    .padding(horizontal = 8.dp)
                    .height(28.dp),
            )
            Text(
                text = formatRecordingClock(totalMs),
                style = AppMonoTypography.monoSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }

        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Surface(
                shape = FlPillShape,
                color = MaterialTheme.colorScheme.secondaryContainer,
                modifier = Modifier
                    .clip(FlPillShape)
                    .clickable(onClick = onCycleSpeed),
            ) {
                Text(
                    text = formatPlaybackSpeed(playback.speed),
                    style = AppMonoTypography.monoSmall,
                    fontWeight = FontWeight.SemiBold,
                    color = MaterialTheme.colorScheme.onSecondaryContainer,
                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 6.dp),
                )
            }

            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(14.dp),
            ) {
                IconButton(
                    onClick = { onSeekRelative(-5_000L) },
                    enabled = isThisActive && !isLoadingThis,
                ) {
                    Icon(Icons.Rounded.Replay5, contentDescription = "快退 5 秒")
                }

                FilledIconButton(
                    onClick = onTogglePlay,
                    shape = CircleShape,
                    colors = IconButtonDefaults.filledIconButtonColors(
                        containerColor = MaterialTheme.colorScheme.primary,
                        contentColor = MaterialTheme.colorScheme.onPrimary,
                    ),
                    modifier = Modifier.size(48.dp),
                ) {
                    if (isLoadingThis) {
                        CircularProgressIndicator(
                            modifier = Modifier.size(20.dp),
                            strokeWidth = 2.dp,
                            color = MaterialTheme.colorScheme.onPrimary,
                        )
                    } else {
                        Icon(
                            imageVector = if (isPlayingThis) Icons.Rounded.Pause else Icons.Rounded.PlayArrow,
                            contentDescription = if (isPlayingThis) "暂停" else "播放",
                            modifier = Modifier.size(26.dp),
                        )
                    }
                }

                IconButton(
                    onClick = { onSeekRelative(5_000L) },
                    enabled = isThisActive && !isLoadingThis,
                ) {
                    Icon(Icons.Rounded.Forward5, contentDescription = "快进 5 秒")
                }
            }

            Spacer(modifier = Modifier.width(52.dp))
        }
    }
}
