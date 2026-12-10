package com.agentreact.android.ui.voice

import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.animateContentSize
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.VolumeUp
import androidx.compose.material.icons.rounded.BluetoothAudio
import androidx.compose.material.icons.rounded.CallEnd
import androidx.compose.material.icons.rounded.GraphicEq
import androidx.compose.material.icons.rounded.Hearing
import androidx.compose.material.icons.rounded.KeyboardArrowDown
import androidx.compose.material.icons.rounded.KeyboardArrowUp
import androidx.compose.material.icons.rounded.Mic
import androidx.compose.material.icons.rounded.MicOff
import androidx.compose.material.icons.rounded.Stop
import androidx.compose.material3.FilledIconButton
import androidx.compose.material3.FilledTonalIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButtonDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.scale
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentreact.android.core.audio.AudioRoute
import com.agentreact.android.ui.theme.FlPillShape
import com.agentreact.android.ui.theme.FlStatusBadge
import com.agentreact.android.ui.theme.FlStatusPill
import com.agentreact.android.voice.CallVisualState
import com.agentreact.android.voice.CaptionRole
import com.agentreact.android.voice.VoiceCallUiState
import kotlinx.coroutines.delay

@Composable
fun VoiceCallScreen(
    uiState: VoiceCallUiState,
    voiceLabel: String,
    kbCount: Int,
    onToggleMute: () -> Unit,
    onCycleAudioRoute: () -> Unit,
    onManualInterrupt: () -> Unit,
    onHangUp: () -> Unit,
) {
    var captionsExpanded by remember { mutableStateOf(false) }
    var elapsedSeconds by remember(uiState.active) { mutableIntStateOf(0) }
    val captionListState = rememberLazyListState()

    LaunchedEffect(uiState.active) {
        if (!uiState.active) return@LaunchedEffect
        elapsedSeconds = 0
        while (true) {
            delay(1000)
            elapsedSeconds += 1
        }
    }

    LaunchedEffect(uiState.captions.size, uiState.captions.lastOrNull()?.text?.length, captionsExpanded) {
        if (captionsExpanded && uiState.captions.isNotEmpty()) {
            captionListState.animateScrollToItem(uiState.captions.lastIndex)
        }
    }

    val durationText = remember(elapsedSeconds) {
        "%02d:%02d".format(elapsedSeconds / 60, elapsedSeconds % 60)
    }

    val (statusTitle, statusSub) = when (uiState.visualState) {
        CallVisualState.CONNECTING -> "正在连接…" to "启用全双工音频与回声消除"
        CallVisualState.MUTED -> "已静音" to "轻点下方麦克风恢复对话"
        CallVisualState.CHECKING_BARGE_IN -> "识别插话中…" to "随口附和不会中断播报"
        CallVisualState.SPEAKING -> "正在回答" to "直接开口即可打断"
        CallVisualState.THINKING -> "思考中…" to "正在生成语音回复"
        CallVisualState.LISTENING_ACTIVE -> "正在聆听…" to "说完停顿自动发送"
        CallVisualState.LISTENING_IDLE, CallVisualState.OFF -> "请说话" to "通话中 · $durationText"
    }

    val routeLabel = when (uiState.audioRoute) {
        AudioRoute.SPEAKER -> "扬声器"
        AudioRoute.EARPIECE -> "听筒"
        AudioRoute.BLUETOOTH -> "蓝牙"
    }
    val routeIcon = when (uiState.audioRoute) {
        AudioRoute.SPEAKER -> Icons.AutoMirrored.Rounded.VolumeUp
        AudioRoute.EARPIECE -> Icons.Rounded.Hearing
        AudioRoute.BLUETOOTH -> Icons.Rounded.BluetoothAudio
    }

    val infiniteTransition = rememberInfiniteTransition(label = "orb_breathe")
    val breatheScale by infiniteTransition.animateFloat(
        initialValue = 0.95f,
        targetValue = 1.07f,
        animationSpec = infiniteRepeatable(
            animation = tween(durationMillis = 1900, easing = FastOutSlowInEasing),
            repeatMode = RepeatMode.Reverse,
        ),
        label = "breathe",
    )
    val outerWaveScale by infiniteTransition.animateFloat(
        initialValue = 0.98f,
        targetValue = 1.15f,
        animationSpec = infiniteRepeatable(
            animation = tween(durationMillis = 2400, easing = FastOutSlowInEasing),
            repeatMode = RepeatMode.Reverse,
        ),
        label = "outer_wave",
    )
    val ampBoost by animateFloatAsState(
        targetValue = if (uiState.muted) 0f else (uiState.amplitude * 0.24f),
        animationSpec = tween(durationMillis = 120),
        label = "amp_boost",
    )

    val targetOrbColor = when (uiState.visualState) {
        CallVisualState.MUTED -> MaterialTheme.colorScheme.outline
        CallVisualState.CHECKING_BARGE_IN -> MaterialTheme.colorScheme.tertiary
        CallVisualState.LISTENING_ACTIVE -> MaterialTheme.colorScheme.secondary
        CallVisualState.SPEAKING -> MaterialTheme.colorScheme.primary
        CallVisualState.THINKING -> MaterialTheme.colorScheme.tertiary
        else -> MaterialTheme.colorScheme.primary
    }
    val orbPrimary by animateColorAsState(
        targetValue = targetOrbColor,
        animationSpec = tween(durationMillis = 420),
        label = "orb_color",
    )

    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(MaterialTheme.colorScheme.background),
    ) {
        // 状态自适应柔和氛围光晕背景
        Box(
            modifier = Modifier
                .fillMaxSize()
                .background(
                    Brush.radialGradient(
                        colors = listOf(
                            orbPrimary.copy(alpha = 0.16f),
                            orbPrimary.copy(alpha = 0.04f),
                            Color.Transparent,
                        ),
                        radius = 900f,
                    ),
                ),
        )

        Column(
            modifier = Modifier
                .fillMaxSize()
                .statusBarsPadding()
                .navigationBarsPadding()
                .padding(horizontal = 20.dp, vertical = 14.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                FlStatusPill(
                    text = "$voiceLabel · $durationText",
                    dotColor = orbPrimary,
                    modifier = Modifier.weight(1f, fill = false),
                )
                Spacer(modifier = Modifier.width(10.dp))
                Surface(
                    shape = FlPillShape,
                    color = MaterialTheme.colorScheme.surfaceContainerHigh,
                    border = BorderStroke(0.6.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.3f)),
                    modifier = Modifier
                        .clip(FlPillShape)
                        .clickable(onClick = onCycleAudioRoute),
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(5.dp),
                    ) {
                        Icon(
                            routeIcon,
                            contentDescription = routeLabel,
                            tint = MaterialTheme.colorScheme.primary,
                            modifier = Modifier.size(16.dp),
                        )
                        Text(routeLabel, style = MaterialTheme.typography.labelMedium, maxLines = 1)
                    }
                }
            }

            if (kbCount > 0) {
                Spacer(modifier = Modifier.height(10.dp))
                FlStatusPill(text = "已挂载 $kbCount 个知识库", dotColor = MaterialTheme.colorScheme.tertiary)
            }

            Spacer(modifier = Modifier.weight(1f))

            // 三层声波响应光球
            Box(
                modifier = Modifier.size(236.dp),
                contentAlignment = Alignment.Center,
            ) {
                Box(
                    modifier = Modifier
                        .size(220.dp)
                        .scale(outerWaveScale + ampBoost * 0.9f)
                        .clip(CircleShape)
                        .background(orbPrimary.copy(alpha = 0.09f)),
                )
                Box(
                    modifier = Modifier
                        .size(182.dp)
                        .scale(breatheScale + ampBoost)
                        .clip(CircleShape)
                        .background(orbPrimary.copy(alpha = 0.18f)),
                )
                Box(
                    modifier = Modifier
                        .size(138.dp)
                        .scale(1f + ampBoost * 0.72f)
                        .clip(CircleShape)
                        .background(
                            Brush.radialGradient(
                                colors = listOf(
                                    orbPrimary,
                                    orbPrimary.copy(alpha = 0.68f),
                                ),
                            ),
                        ),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(
                        imageVector = if (uiState.muted) Icons.Rounded.MicOff else Icons.Rounded.GraphicEq,
                        contentDescription = null,
                        tint = MaterialTheme.colorScheme.onPrimary,
                        modifier = Modifier.size(44.dp),
                    )
                }
            }

            Spacer(modifier = Modifier.height(24.dp))

            Text(
                text = statusTitle,
                style = MaterialTheme.typography.headlineSmall,
                fontWeight = FontWeight.SemiBold,
                color = MaterialTheme.colorScheme.onSurface,
            )
            Spacer(modifier = Modifier.height(6.dp))
            Text(
                text = statusSub,
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                textAlign = TextAlign.Center,
            )

            if (!uiState.bargeInHint.isNullOrBlank()) {
                Spacer(modifier = Modifier.height(10.dp))
                FlStatusPill(text = uiState.bargeInHint, dotColor = MaterialTheme.colorScheme.primary)
            }

            if (!uiState.error.isNullOrBlank()) {
                Spacer(modifier = Modifier.height(10.dp))
                Surface(
                    shape = RoundedCornerShape(16.dp),
                    color = MaterialTheme.colorScheme.errorContainer,
                ) {
                    Text(
                        text = uiState.error,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onErrorContainer,
                        modifier = Modifier.padding(horizontal = 14.dp, vertical = 8.dp),
                    )
                }
            }

            Spacer(modifier = Modifier.weight(1f))

            // 实时字幕卡片
            if (uiState.captions.isNotEmpty()) {
                Surface(
                    shape = RoundedCornerShape(22.dp),
                    color = MaterialTheme.colorScheme.surfaceContainerLow,
                    border = BorderStroke(0.8.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.28f)),
                    modifier = Modifier
                        .fillMaxWidth()
                        .animateContentSize()
                        .clip(RoundedCornerShape(22.dp))
                        .clickable { captionsExpanded = !captionsExpanded },
                ) {
                    Column(modifier = Modifier.padding(horizontal = 16.dp, vertical = 12.dp)) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                text = if (captionsExpanded) "实时字幕（点击收起）" else "实时字幕（点击展开）",
                                style = MaterialTheme.typography.labelMedium,
                                fontWeight = FontWeight.SemiBold,
                                color = MaterialTheme.colorScheme.primary,
                            )
                            Icon(
                                imageVector = if (captionsExpanded) Icons.Rounded.KeyboardArrowDown else Icons.Rounded.KeyboardArrowUp,
                                contentDescription = null,
                                tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                modifier = Modifier.size(18.dp),
                            )
                        }
                        Spacer(modifier = Modifier.height(8.dp))
                        if (captionsExpanded) {
                            LazyColumn(
                                state = captionListState,
                                modifier = Modifier.heightIn(max = 200.dp),
                                verticalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                items(uiState.captions) { item ->
                                    val isUser = item.role == CaptionRole.USER
                                    Row(
                                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                                        verticalAlignment = Alignment.Top,
                                    ) {
                                        FlStatusBadge(
                                            text = if (isUser) "你" else "助手",
                                            containerColor = if (isUser) {
                                                MaterialTheme.colorScheme.surfaceContainerHigh
                                            } else {
                                                MaterialTheme.colorScheme.primaryContainer
                                            },
                                            contentColor = if (isUser) {
                                                MaterialTheme.colorScheme.onSurfaceVariant
                                            } else {
                                                MaterialTheme.colorScheme.onPrimaryContainer
                                            },
                                        )
                                        Text(
                                            text = item.text,
                                            style = MaterialTheme.typography.bodyMedium,
                                            color = if (isUser) MaterialTheme.colorScheme.onSurfaceVariant else MaterialTheme.colorScheme.onSurface,
                                            modifier = Modifier.weight(1f),
                                        )
                                    }
                                }
                            }
                        } else {
                            val latest = uiState.captions.last()
                            val isUser = latest.role == CaptionRole.USER
                            Row(
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                FlStatusBadge(
                                    text = if (isUser) "你" else "助手",
                                    containerColor = if (isUser) {
                                        MaterialTheme.colorScheme.surfaceContainerHigh
                                    } else {
                                        MaterialTheme.colorScheme.primaryContainer
                                    },
                                    contentColor = if (isUser) {
                                        MaterialTheme.colorScheme.onSurfaceVariant
                                    } else {
                                        MaterialTheme.colorScheme.onPrimaryContainer
                                    },
                                )
                                Text(
                                    text = latest.text,
                                    style = MaterialTheme.typography.bodyMedium,
                                    maxLines = 2,
                                    overflow = TextOverflow.Ellipsis,
                                    color = MaterialTheme.colorScheme.onSurface,
                                    modifier = Modifier.weight(1f),
                                )
                            }
                        }
                    }
                }
                Spacer(modifier = Modifier.height(16.dp))
            }

            // 底部悬浮控制舱
            val canInterrupt = uiState.visualState == CallVisualState.SPEAKING || uiState.visualState == CallVisualState.THINKING
            Surface(
                shape = RoundedCornerShape(30.dp),
                color = MaterialTheme.colorScheme.surfaceContainerLow,
                border = BorderStroke(0.8.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.28f)),
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(bottom = 6.dp),
            ) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 16.dp, vertical = 14.dp),
                    horizontalArrangement = Arrangement.SpaceEvenly,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(horizontalAlignment = Alignment.CenterHorizontally) {
                        FilledTonalIconButton(
                            onClick = onToggleMute,
                            modifier = Modifier.size(56.dp),
                            colors = IconButtonDefaults.filledTonalIconButtonColors(
                                containerColor = if (uiState.muted) {
                                    MaterialTheme.colorScheme.tertiaryContainer
                                } else {
                                    MaterialTheme.colorScheme.surfaceContainerHigh
                                },
                            ),
                        ) {
                            Icon(
                                imageVector = if (uiState.muted) Icons.Rounded.MicOff else Icons.Rounded.Mic,
                                contentDescription = if (uiState.muted) "取消静音" else "静音",
                                modifier = Modifier.size(24.dp),
                            )
                        }
                        Spacer(modifier = Modifier.height(6.dp))
                        Text(
                            if (uiState.muted) "已静音" else "静音",
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }

                    Column(horizontalAlignment = Alignment.CenterHorizontally) {
                        FilledIconButton(
                            onClick = onHangUp,
                            modifier = Modifier.size(68.dp),
                            colors = IconButtonDefaults.filledIconButtonColors(
                                containerColor = MaterialTheme.colorScheme.error,
                                contentColor = MaterialTheme.colorScheme.onError,
                            ),
                        ) {
                            Icon(
                                imageVector = Icons.Rounded.CallEnd,
                                contentDescription = "挂断通话",
                                modifier = Modifier.size(28.dp),
                            )
                        }
                        Spacer(modifier = Modifier.height(6.dp))
                        Text(
                            "挂断",
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.error,
                            fontWeight = FontWeight.Medium,
                        )
                    }

                    Column(horizontalAlignment = Alignment.CenterHorizontally) {
                        FilledTonalIconButton(
                            onClick = onManualInterrupt,
                            enabled = canInterrupt,
                            modifier = Modifier.size(56.dp),
                        ) {
                            Icon(
                                imageVector = Icons.Rounded.Stop,
                                contentDescription = "手动打断",
                                modifier = Modifier.size(24.dp),
                            )
                        }
                        Spacer(modifier = Modifier.height(6.dp))
                        Text(
                            "打断",
                            style = MaterialTheme.typography.labelSmall,
                            color = if (canInterrupt) {
                                MaterialTheme.colorScheme.onSurfaceVariant
                            } else {
                                MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.45f)
                            },
                        )
                    }
                }
            }
        }
    }
}
