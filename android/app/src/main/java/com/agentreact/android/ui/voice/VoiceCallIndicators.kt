package com.agentreact.android.ui.voice

import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import com.agentreact.android.ui.theme.FlStatusBadge
import com.agentreact.android.voice.CallVisualState
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.StateFlow

@Composable
internal fun VoiceStateDots(visualState: CallVisualState) {
    val infiniteTransition = rememberInfiniteTransition(label = "voice_dots")
    val isWave = visualState == CallVisualState.CONNECTING ||
        visualState == CallVisualState.RECONNECTING ||
        visualState == CallVisualState.THINKING
    val periodMs = if (visualState == CallVisualState.THINKING) 540 else 900
    val dotColor = if (visualState == CallVisualState.SPEAKING) {
        MaterialTheme.colorScheme.primary
    } else {
        MaterialTheme.colorScheme.outline
    }

    Row(
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        repeat(3) { idx ->
            val scale by infiniteTransition.animateFloat(
                initialValue = if (visualState == CallVisualState.MUTED) 1f else 0.78f,
                targetValue = if (visualState == CallVisualState.MUTED) 1f else if (isWave) 1.32f else 1.08f,
                animationSpec = infiniteRepeatable(
                    animation = tween(
                        durationMillis = periodMs,
                        delayMillis = idx * 150,
                        easing = FastOutSlowInEasing,
                    ),
                    repeatMode = RepeatMode.Reverse,
                ),
                label = "dot_$idx",
            )
            Box(
                modifier = Modifier
                    .size(10.dp)
                    .graphicsLayer {
                        scaleX = scale
                        scaleY = scale
                        alpha = if (visualState == CallVisualState.MUTED) 0.35f else 0.9f
                    }
                    .clip(CircleShape)
                    .background(dotColor),
            )
        }
    }
}

@Composable
internal fun VoiceCallOrb(
    orbPrimary: Color,
    visualState: CallVisualState,
    muted: Boolean,
    isDark: Boolean,
    amplitudeFlow: StateFlow<Float>,
) {
    val amplitude by amplitudeFlow.collectAsState()
    val infiniteTransition = rememberInfiniteTransition(label = "orb_breathe")
    val breatheDuration = when (visualState) {
        CallVisualState.THINKING -> 1800
        else -> 2400
    }
    val breatheTarget = when (visualState) {
        CallVisualState.MUTED -> 1.0f
        CallVisualState.THINKING -> 1.05f
        CallVisualState.CONNECTING, CallVisualState.RECONNECTING -> 1.08f
        else -> 1.12f
    }
    val breatheScale = infiniteTransition.animateFloat(
        initialValue = 1.0f,
        targetValue = breatheTarget,
        animationSpec = infiniteRepeatable(
            animation = tween(durationMillis = breatheDuration, easing = FastOutSlowInEasing),
            repeatMode = RepeatMode.Reverse,
        ),
        label = "breathe",
    )
    val ampBoost = animateFloatAsState(
        targetValue = if (muted) 0f else (amplitude * 0.22f),
        animationSpec = tween(durationMillis = 120),
        label = "amp_boost",
    )

    val baseAlpha = when {
        muted -> 0.15f
        visualState == CallVisualState.SPEAKING -> 0.20f
        isDark -> 0.25f
        else -> 0.45f
    }

    // 256dp 居中柔和光球（在绘制阶段通过 graphicsLayer 读取动画值，杜绝整屏 60fps 重组）
    Box(
        modifier = Modifier.size(256.dp),
        contentAlignment = Alignment.Center,
    ) {
        Box(
            modifier = Modifier
                .size(256.dp)
                .graphicsLayer {
                    val s = if (muted) 1f else breatheScale.value + ampBoost.value
                    scaleX = s
                    scaleY = s
                }
                .clip(CircleShape)
                .background(orbPrimary.copy(alpha = baseAlpha)),
        )
        Box(
            modifier = Modifier
                .size(184.dp)
                .graphicsLayer {
                    val s = if (muted) 1f else 1f + (breatheScale.value - 1f) * 0.65f + ampBoost.value * 0.8f
                    scaleX = s
                    scaleY = s
                }
                .clip(CircleShape)
                .background(orbPrimary.copy(alpha = (baseAlpha * 1.25f).coerceAtMost(0.55f))),
        )
    }
}

@Composable
internal fun CallStatusSubtitle(
    active: Boolean,
    visualState: CallVisualState,
    connectionQuality: String,
) {
    var elapsedSeconds by remember(active) { mutableIntStateOf(0) }

    LaunchedEffect(active) {
        if (!active) return@LaunchedEffect
        elapsedSeconds = 0
        while (true) {
            delay(1000)
            elapsedSeconds += 1
        }
    }

    val statusSub = when (visualState) {
        CallVisualState.CONNECTING -> "正在准备语音对话"
        CallVisualState.RECONNECTING -> "正在尝试恢复语音通话，请稍候"
        CallVisualState.MUTED -> "轻点下方麦克风恢复对话"
        CallVisualState.SOFT_PAUSED -> "继续说话可打断，停顿后恢复回答"
        CallVisualState.SPEAKING -> "直接开口即可打断"
        CallVisualState.THINKING -> "正在生成语音回复"
        CallVisualState.LISTENING_ACTIVE -> "说完停顿自动发送"
        CallVisualState.LISTENING_IDLE, CallVisualState.OFF -> {
            val durationText = "%02d:%02d".format(elapsedSeconds / 60, elapsedSeconds % 60)
            "通话中 · $durationText"
        }
    }

    val qualityBadge = when (connectionQuality) {
        "lost" -> "网络中断"
        "poor" -> "弱网"
        else -> null
    }

    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(
            text = statusSub,
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            textAlign = TextAlign.Center,
        )
        if (qualityBadge != null) {
            FlStatusBadge(
                text = qualityBadge,
                containerColor = if (connectionQuality == "lost") {
                    MaterialTheme.colorScheme.errorContainer
                } else {
                    MaterialTheme.colorScheme.tertiaryContainer
                },
                contentColor = if (connectionQuality == "lost") {
                    MaterialTheme.colorScheme.onErrorContainer
                } else {
                    MaterialTheme.colorScheme.onTertiaryContainer
                },
            )
        }
    }
}
