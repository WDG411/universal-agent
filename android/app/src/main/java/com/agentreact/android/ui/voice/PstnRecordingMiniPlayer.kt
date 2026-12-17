package com.agentreact.android.ui.voice

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.GraphicEq
import androidx.compose.material.icons.rounded.Pause
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.Subtitles
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilledIconButton
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButtonDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Slider
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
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
import androidx.compose.ui.unit.dp
import com.agentreact.android.core.audio.LocalPstnPlayback
import com.agentreact.android.core.audio.formatPlaybackSpeed
import com.agentreact.android.core.audio.formatRecordingClock
import com.agentreact.android.core.network.PstnCallRecord
import com.agentreact.android.ui.theme.AppMonoTypography
import com.agentreact.android.ui.theme.FlInnerShape
import com.agentreact.android.ui.theme.FlPillShape

/**
 * 紧凑型通话录音迷你播放器（参考 Muse / 小豆归档卡片样式）：
 * - 嵌入于对话内的「📋 通话归档」卡片与「最近代打记录」卡片；
 * - 支持直接播放/暂停、进度条拖动、倍速切换及一键打开「边听边看」双端字幕时间轴。
 */
@Composable
fun PstnRecordingMiniPlayer(
    call: PstnCallRecord,
    modifier: Modifier = Modifier,
    compact: Boolean = false,
    onOpenReplay: (() -> Unit)? = null,
) {
    val controller = LocalPstnPlayback.current ?: return
    val callId = call.callId?.takeIf { it.isNotBlank() } ?: return
    val playback by controller.playback.collectAsState()

    val isReady = call.recordingStatus == "ready"
    val isProcessing = call.recordingStatus == "processing"
    val isThisActive = playback.activeCallId == callId
    val isLoadingThis = isThisActive && playback.isLoading
    val isPlayingThis = isThisActive && playback.isPlaying
    val effectiveDurationMs = when {
        isThisActive && playback.durationMs > 0L -> playback.durationMs
        call.recordingDurationMs > 0L -> call.recordingDurationMs
        else -> call.durationMs
    }.coerceAtLeast(1L)
    val livePositionMs = if (isThisActive) playback.positionMs.coerceIn(0L, effectiveDurationMs) else 0L

    var dragging by remember(callId) { mutableStateOf(false) }
    var dragRatio by remember(callId) { mutableFloatStateOf(0f) }
    val displayRatio = if (dragging) {
        dragRatio
    } else {
        (livePositionMs.toFloat() / effectiveDurationMs.toFloat()).coerceIn(0f, 1f)
    }
    val displayPositionMs = if (dragging) {
        (dragRatio * effectiveDurationMs).toLong()
    } else {
        livePositionMs
    }

    val openReplayAction = onOpenReplay ?: { controller.openReplay(callId, call) }

    if (isProcessing) {
        Surface(
            shape = FlInnerShape,
            color = MaterialTheme.colorScheme.surfaceContainerHigh.copy(alpha = 0.72f),
            border = BorderStroke(0.6.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f)),
            modifier = modifier.fillMaxWidth(),
        ) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 12.dp, vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                CircularProgressIndicator(
                    modifier = Modifier.size(15.dp),
                    strokeWidth = 2.dp,
                )
                Text(
                    text = "通话录音转码归档中…",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.weight(1f),
                )
                ReplayEntryPill(label = "字幕时间轴", onClick = openReplayAction)
            }
        }
        return
    }

    if (!isReady) {
        if (call.turnCount > 0 || call.durationMs > 0L) {
            Row(
                modifier = modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.End,
            ) {
                ReplayEntryPill(label = "查看对话时间轴", onClick = openReplayAction)
            }
        }
        return
    }

    Surface(
        shape = FlInnerShape,
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        border = BorderStroke(
            width = if (isPlayingThis) 1.dp else 0.7.dp,
            color = if (isPlayingThis) {
                MaterialTheme.colorScheme.primary.copy(alpha = 0.5f)
            } else {
                MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f)
            },
        ),
        modifier = modifier.fillMaxWidth(),
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 10.dp, vertical = if (compact) 6.dp else 8.dp),
            verticalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                FilledIconButton(
                    onClick = { controller.togglePlay(callId, effectiveDurationMs) },
                    shape = CircleShape,
                    colors = IconButtonDefaults.filledIconButtonColors(
                        containerColor = MaterialTheme.colorScheme.primary,
                        contentColor = MaterialTheme.colorScheme.onPrimary,
                    ),
                    modifier = Modifier.size(if (compact) 32.dp else 36.dp),
                ) {
                    if (isLoadingThis) {
                        CircularProgressIndicator(
                            modifier = Modifier.size(16.dp),
                            strokeWidth = 2.dp,
                            color = MaterialTheme.colorScheme.onPrimary,
                        )
                    } else {
                        Icon(
                            imageVector = if (isPlayingThis) Icons.Rounded.Pause else Icons.Rounded.PlayArrow,
                            contentDescription = if (isPlayingThis) "暂停录音" else "播放录音",
                            modifier = Modifier.size(if (compact) 18.dp else 20.dp),
                        )
                    }
                }

                Column(modifier = Modifier.weight(1f)) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.GraphicEq,
                            contentDescription = null,
                            tint = MaterialTheme.colorScheme.primary,
                            modifier = Modifier.size(14.dp),
                        )
                        Spacer(modifier = Modifier.width(4.dp))
                        Text(
                            text = "通话原声",
                            style = MaterialTheme.typography.labelMedium,
                            fontWeight = FontWeight.SemiBold,
                            color = MaterialTheme.colorScheme.onSurface,
                        )
                        Spacer(modifier = Modifier.weight(1f))
                        Text(
                            text = "${formatRecordingClock(displayPositionMs)} / ${formatRecordingClock(effectiveDurationMs)}",
                            style = AppMonoTypography.monoSmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    Slider(
                        value = displayRatio,
                        onValueChange = { v ->
                            dragging = true
                            dragRatio = v
                        },
                        onValueChangeFinished = {
                            val targetMs = (dragRatio * effectiveDurationMs).toLong()
                            dragging = false
                            controller.seekTo(
                                callId = callId,
                                positionMs = targetMs,
                                hintDurationMs = effectiveDurationMs,
                                autoPlay = true,
                            )
                        },
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(26.dp),
                    )
                }
            }

            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                Surface(
                    shape = FlPillShape,
                    color = MaterialTheme.colorScheme.secondaryContainer.copy(alpha = 0.7f),
                    modifier = Modifier
                        .clip(FlPillShape)
                        .clickable { controller.cycleSpeed() },
                ) {
                    Text(
                        text = formatPlaybackSpeed(playback.speed),
                        style = AppMonoTypography.monoSmall,
                        fontWeight = FontWeight.SemiBold,
                        color = MaterialTheme.colorScheme.onSecondaryContainer,
                        modifier = Modifier.padding(horizontal = 8.dp, vertical = 3.dp),
                    )
                }

                ReplayEntryPill(label = "边听边看", onClick = openReplayAction)
            }
        }
    }
}

@Composable
private fun ReplayEntryPill(
    label: String,
    onClick: () -> Unit,
) {
    FilledTonalButton(
        onClick = onClick,
        shape = FlPillShape,
        contentPadding = PaddingValues(horizontal = 10.dp, vertical = 2.dp),
        modifier = Modifier.height(28.dp),
    ) {
        Icon(
            imageVector = Icons.Rounded.Subtitles,
            contentDescription = null,
            modifier = Modifier.size(14.dp),
        )
        Spacer(modifier = Modifier.width(4.dp))
        Text(text = label, style = MaterialTheme.typography.labelSmall)
    }
}
