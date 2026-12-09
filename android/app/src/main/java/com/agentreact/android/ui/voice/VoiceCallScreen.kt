package com.agentreact.android.ui.voice

import androidx.compose.animation.animateContentSize
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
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
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentreact.android.core.audio.AudioRoute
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
        initialValue = 0.96f,
        targetValue = 1.05f,
        animationSpec = infiniteRepeatable(
            animation = tween(durationMillis = 1800, easing = FastOutSlowInEasing),
            repeatMode = RepeatMode.Reverse,
        ),
        label = "breathe",
    )
    val ampBoost by animateFloatAsState(
        targetValue = if (uiState.muted) 0f else (uiState.amplitude * 0.22f),
        label = "amp_boost",
    )

    val orbPrimary = when (uiState.visualState) {
        CallVisualState.MUTED -> MaterialTheme.colorScheme.outline
        CallVisualState.CHECKING_BARGE_IN -> MaterialTheme.colorScheme.tertiary
        CallVisualState.LISTENING_ACTIVE -> MaterialTheme.colorScheme.secondary
        CallVisualState.SPEAKING -> MaterialTheme.colorScheme.primary
        CallVisualState.THINKING -> MaterialTheme.colorScheme.tertiary
        else -> MaterialTheme.colorScheme.primary
    }

    Surface(
        modifier = Modifier.fillMaxSize(),
        color = MaterialTheme.colorScheme.surface,
    ) {
        Column(
            modifier = Modifier
                .fillMaxSize()
                .statusBarsPadding()
                .navigationBarsPadding()
                .padding(horizontal = 20.dp, vertical = 12.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Surface(
                    shape = RoundedCornerShape(999.dp),
                    color = MaterialTheme.colorScheme.surfaceContainerHigh,
                    modifier = Modifier.weight(1f, fill = false),
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        Box(
                            modifier = Modifier
                                .size(8.dp)
                                .clip(CircleShape)
                                .background(MaterialTheme.colorScheme.primary),
                        )
                        Text(
                            text = "$voiceLabel · $durationText",
                            style = MaterialTheme.typography.labelMedium,
                            color = MaterialTheme.colorScheme.onSurface,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
                Spacer(modifier = Modifier.width(10.dp))
                Surface(
                    shape = RoundedCornerShape(999.dp),
                    color = MaterialTheme.colorScheme.surfaceContainerHigh,
                    modifier = Modifier
                        .clip(RoundedCornerShape(999.dp))
                        .clickable(onClick = onCycleAudioRoute),
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        Icon(routeIcon, contentDescription = routeLabel, modifier = Modifier.size(16.dp))
                        Text(routeLabel, style = MaterialTheme.typography.labelMedium, maxLines = 1)
                    }
                }
            }

            if (kbCount > 0) {
                Spacer(modifier = Modifier.height(8.dp))
                FlStatusPill(text = "已挂载 $kbCount 个知识库", dotColor = MaterialTheme.colorScheme.tertiary)
            }

            Spacer(modifier = Modifier.weight(1f))

            Box(
                modifier = Modifier.size(210.dp),
                contentAlignment = Alignment.Center,
            ) {
                Box(
                    modifier = Modifier
                        .size(196.dp)
                        .scale(breatheScale + ampBoost)
                        .clip(CircleShape)
                        .background(orbPrimary.copy(alpha = 0.16f)),
                )
                Box(
                    modifier = Modifier
                        .size(148.dp)
                        .scale(1f + ampBoost * 0.8f)
                        .clip(CircleShape)
                        .background(
                            Brush.radialGradient(
                                colors = listOf(
                                    orbPrimary.copy(alpha = 0.94f),
                                    orbPrimary.copy(alpha = 0.62f),
                                ),
                            ),
                        ),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(
                        imageVector = Icons.Rounded.GraphicEq,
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

            if (uiState.captions.isNotEmpty()) {
                Surface(
                    shape = RoundedCornerShape(24.dp),
                    color = MaterialTheme.colorScheme.surfaceContainerLow,
                    modifier = Modifier
                        .fillMaxWidth()
                        .animateContentSize()
                        .clip(RoundedCornerShape(24.dp))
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
                                    Text(
                                        text = "${if (isUser) "你：" else "助手："}${item.text}",
                                        style = MaterialTheme.typography.bodyMedium,
                                        color = if (isUser) MaterialTheme.colorScheme.onSurfaceVariant else MaterialTheme.colorScheme.onSurface,
                                    )
                                }
                            }
                        } else {
                            val latest = uiState.captions.last()
                            val isUser = latest.role == CaptionRole.USER
                            Text(
                                text = "${if (isUser) "你：" else "助手："}${latest.text}",
                                style = MaterialTheme.typography.bodyMedium,
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis,
                                color = MaterialTheme.colorScheme.onSurface,
                            )
                        }
                    }
                }
                Spacer(modifier = Modifier.height(20.dp))
            }

            val canInterrupt = uiState.visualState == CallVisualState.SPEAKING || uiState.visualState == CallVisualState.THINKING
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(bottom = 12.dp),
                horizontalArrangement = Arrangement.SpaceEvenly,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(horizontalAlignment = Alignment.CenterHorizontally) {
                    FilledTonalIconButton(
                        onClick = onToggleMute,
                        modifier = Modifier.size(60.dp),
                        colors = IconButtonDefaults.filledTonalIconButtonColors(
                            containerColor = if (uiState.muted) MaterialTheme.colorScheme.tertiaryContainer else MaterialTheme.colorScheme.surfaceContainerHigh,
                        ),
                    ) {
                        Icon(
                            imageVector = if (uiState.muted) Icons.Rounded.MicOff else Icons.Rounded.Mic,
                            contentDescription = if (uiState.muted) "取消静音" else "静音",
                            modifier = Modifier.size(26.dp),
                        )
                    }
                    Spacer(modifier = Modifier.height(6.dp))
                    Text(if (uiState.muted) "已静音" else "静音", style = MaterialTheme.typography.labelMedium)
                }

                Column(horizontalAlignment = Alignment.CenterHorizontally) {
                    FilledIconButton(
                        onClick = onHangUp,
                        modifier = Modifier.size(72.dp),
                        colors = IconButtonDefaults.filledIconButtonColors(
                            containerColor = MaterialTheme.colorScheme.error,
                            contentColor = MaterialTheme.colorScheme.onError,
                        ),
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.CallEnd,
                            contentDescription = "挂断通话",
                            modifier = Modifier.size(30.dp),
                        )
                    }
                    Spacer(modifier = Modifier.height(6.dp))
                    Text("挂断", style = MaterialTheme.typography.labelMedium)
                }

                Column(horizontalAlignment = Alignment.CenterHorizontally) {
                    FilledTonalIconButton(
                        onClick = onManualInterrupt,
                        enabled = canInterrupt,
                        modifier = Modifier.size(60.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Stop,
                            contentDescription = "手动打断",
                            modifier = Modifier.size(26.dp),
                        )
                    }
                    Spacer(modifier = Modifier.height(6.dp))
                    Text("打断", style = MaterialTheme.typography.labelMedium)
                }
            }
        }
    }
}
