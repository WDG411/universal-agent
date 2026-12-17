package com.agentreact.android.ui.theme

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.wrapContentWidth
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.PriorityHigh
import androidx.compose.material.icons.rounded.Info
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.zIndex
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import java.util.UUID

/**
 * 共享异步操作状态：供知识库、模型控制台与系统控制台复用，
 * 成功提示与报错通过全应用统一的顶部悬浮消息系统组件 [AppMessageHost] 呈现，不挤压页面布局。
 */
data class AsyncActionState(
    val busy: Boolean = false,
    val transientNotice: String? = null,
    val errorMessage: String? = null,
)

enum class AppFeedbackTone {
    SUCCESS,
    INFO,
    ERROR,
}

@Immutable
data class AppFeedbackMessage(
    val id: Long,
    val message: String,
    val tone: AppFeedbackTone = AppFeedbackTone.SUCCESS,
    val actionLabel: String? = null,
    val durationMs: Long = DEFAULT_SHORT_DURATION_MS,
    val dismissible: Boolean = false,
    val onAction: (() -> Unit)? = null,
) {
    companion object {
        const val DEFAULT_SHORT_DURATION_MS: Long = 2_400L
        const val DEFAULT_LONG_DURATION_MS: Long = 4_200L
    }
}

@Stable
class AppFeedbackController(
    private val scope: CoroutineScope,
) {
    var currentMessage by mutableStateOf<AppFeedbackMessage?>(null)
        private set

    private var nextId: Long = 1L
    private var activeJob: Job? = null
    private val hostStack = mutableStateListOf<String>()

    internal fun registerHost(hostId: String) {
        hostStack.remove(hostId)
        hostStack.add(hostId)
    }

    internal fun unregisterHost(hostId: String) {
        hostStack.remove(hostId)
    }

    internal fun isActiveHost(hostId: String): Boolean {
        return hostStack.lastOrNull() == hostId
    }

    fun show(
        message: String,
        tone: AppFeedbackTone = AppFeedbackTone.SUCCESS,
        actionLabel: String? = null,
        durationMs: Long = if (tone == AppFeedbackTone.ERROR || !actionLabel.isNullOrBlank()) {
            AppFeedbackMessage.DEFAULT_LONG_DURATION_MS
        } else {
            AppFeedbackMessage.DEFAULT_SHORT_DURATION_MS
        },
        onAction: (() -> Unit)? = null,
    ) {
        val text = message.trim()
        if (text.isEmpty()) return
        val normalizedAction = actionLabel?.trim()?.takeIf { it.isNotEmpty() }
        val effectiveDurationMs = durationMs.coerceAtLeast(800L)
        val messageId = nextId++

        activeJob?.cancel()
        currentMessage = AppFeedbackMessage(
            id = messageId,
            message = text,
            tone = tone,
            actionLabel = normalizedAction,
            durationMs = effectiveDurationMs,
            dismissible = tone == AppFeedbackTone.ERROR && normalizedAction == null,
            onAction = onAction,
        )
        activeJob = scope.launch {
            delay(effectiveDurationMs)
            if (currentMessage?.id == messageId) {
                currentMessage = null
            }
        }
    }

    fun showSuccess(
        message: String,
        actionLabel: String? = null,
        onAction: (() -> Unit)? = null,
    ) {
        show(
            message = message,
            tone = AppFeedbackTone.SUCCESS,
            actionLabel = actionLabel,
            durationMs = if (!actionLabel.isNullOrBlank()) {
                AppFeedbackMessage.DEFAULT_LONG_DURATION_MS
            } else {
                AppFeedbackMessage.DEFAULT_SHORT_DURATION_MS
            },
            onAction = onAction,
        )
    }

    fun showInfo(
        message: String,
        actionLabel: String? = null,
        onAction: (() -> Unit)? = null,
    ) {
        show(
            message = message,
            tone = AppFeedbackTone.INFO,
            actionLabel = actionLabel,
            durationMs = if (!actionLabel.isNullOrBlank()) {
                AppFeedbackMessage.DEFAULT_LONG_DURATION_MS
            } else {
                AppFeedbackMessage.DEFAULT_SHORT_DURATION_MS
            },
            onAction = onAction,
        )
    }

    fun showError(
        message: String,
        actionLabel: String? = null,
        onAction: (() -> Unit)? = null,
    ) {
        show(
            message = message,
            tone = AppFeedbackTone.ERROR,
            actionLabel = actionLabel,
            durationMs = AppFeedbackMessage.DEFAULT_LONG_DURATION_MS,
            onAction = onAction,
        )
    }

    fun performAction(messageId: Long) {
        val active = currentMessage ?: return
        if (active.id != messageId) return
        val callback = active.onAction
        dismiss()
        callback?.invoke()
    }

    fun dismiss() {
        activeJob?.cancel()
        activeJob = null
        currentMessage = null
    }
}

@Composable
fun rememberAppFeedbackController(): AppFeedbackController {
    val scope = rememberCoroutineScope()
    return remember(scope) { AppFeedbackController(scope) }
}

val LocalAppFeedback = staticCompositionLocalOf<AppFeedbackController?> { null }

/**
 * 全应用统一的顶部悬浮消息提示宿主（系统级组件）：
 * - 自屏幕顶部（或当前最顶层底部抽屉顶部）滑入展示，自动避让状态栏，不遮挡底部按钮与软键盘；
 * - 通过控制器宿主栈协调主窗口与 `ModalBottomSheet` 独立窗口，保证同一时刻仅在最顶层窗口展示；
 * - 支持向上轻滑快速收起，按语义区分成功、提示与报错样式，支持可选快捷操作按钮。
 */
@Composable
fun AppMessageHost(
    controller: AppFeedbackController,
    modifier: Modifier = Modifier,
    applySystemBarPadding: Boolean = true,
) {
    val hostId = remember { UUID.randomUUID().toString() }
    DisposableEffect(controller, hostId) {
        controller.registerHost(hostId)
        onDispose {
            controller.unregisterHost(hostId)
        }
    }

    val isActiveHost = controller.isActiveHost(hostId)
    val activeMessage = if (isActiveHost) controller.currentMessage else null
    var renderedMessage by remember { mutableStateOf<AppFeedbackMessage?>(null) }
    if (activeMessage != null) {
        renderedMessage = activeMessage
    }

    val baseModifier = if (applySystemBarPadding) {
        modifier
            .fillMaxWidth()
            .statusBarsPadding()
            .padding(horizontal = 20.dp, vertical = 10.dp)
    } else {
        modifier
            .fillMaxWidth()
            .padding(horizontal = 20.dp, vertical = 8.dp)
    }

    Box(
        modifier = baseModifier.zIndex(10f),
        contentAlignment = Alignment.TopCenter,
    ) {
        AnimatedVisibility(
            visible = activeMessage != null,
            enter = slideInVertically(
                animationSpec = spring(
                    dampingRatio = 0.78f,
                    stiffness = Spring.StiffnessMediumLow,
                ),
                initialOffsetY = { fullHeight -> -fullHeight - 28 },
            ) + scaleIn(
                initialScale = 0.92f,
                animationSpec = spring(
                    dampingRatio = 0.82f,
                    stiffness = Spring.StiffnessMedium,
                ),
            ) + fadeIn(
                animationSpec = tween(
                    durationMillis = AppMotion.SurfaceEnterMs,
                    easing = AppMotion.SurfaceEnterEasing,
                ),
            ),
            exit = slideOutVertically(
                animationSpec = tween(
                    durationMillis = AppMotion.SurfaceExitMs,
                    easing = AppMotion.SurfaceExitEasing,
                ),
                targetOffsetY = { fullHeight -> -fullHeight - 24 },
            ) + scaleOut(
                targetScale = 0.94f,
                animationSpec = tween(
                    durationMillis = AppMotion.SurfaceExitMs,
                    easing = AppMotion.SurfaceExitEasing,
                ),
            ) + fadeOut(
                animationSpec = tween(
                    durationMillis = AppMotion.SurfaceExitMs,
                    easing = AppMotion.SurfaceExitEasing,
                ),
            ),
        ) {
            val item = renderedMessage ?: return@AnimatedVisibility
            AppMessageBannerCard(
                item = item,
                onAction = { controller.performAction(item.id) },
                onDismiss = controller::dismiss,
            )
        }
    }
}

@Composable
private fun AppMessageBannerCard(
    item: AppFeedbackMessage,
    onAction: () -> Unit,
    onDismiss: () -> Unit,
) {
    val isDark = MaterialTheme.colorScheme.background.luminance() < 0.5f
    val containerColor = if (isDark) {
        MaterialTheme.colorScheme.surfaceContainerHighest.copy(alpha = 0.96f)
    } else {
        Color(0xFFFCFCFD).copy(alpha = 0.97f)
    }
    val contentColor = MaterialTheme.colorScheme.onSurface
    val accentColor = when (item.tone) {
        AppFeedbackTone.SUCCESS -> if (isDark) Color(0xFF34D399) else Color(0xFF10B981)
        AppFeedbackTone.INFO -> MaterialTheme.colorScheme.primary
        AppFeedbackTone.ERROR -> MaterialTheme.colorScheme.error
    }
    val badgeBgColor = accentColor.copy(alpha = if (isDark) 0.20f else 0.12f)
    val borderColor = when (item.tone) {
        AppFeedbackTone.ERROR -> accentColor.copy(alpha = if (isDark) 0.42f else 0.30f)
        else -> MaterialTheme.colorScheme.outlineVariant.copy(alpha = if (isDark) 0.45f else 0.60f)
    }
    val icon = when (item.tone) {
        AppFeedbackTone.SUCCESS -> Icons.Rounded.Check
        AppFeedbackTone.INFO -> Icons.Rounded.Info
        AppFeedbackTone.ERROR -> Icons.Rounded.PriorityHigh
    }

    Surface(
        shape = RoundedCornerShape(24.dp),
        color = containerColor,
        contentColor = contentColor,
        shadowElevation = if (isDark) 10.dp else 8.dp,
        tonalElevation = 0.dp,
        border = BorderStroke(0.8.dp, borderColor),
        modifier = Modifier
            .wrapContentWidth()
            .widthIn(min = 148.dp, max = 380.dp)
            .pointerInput(item.id) {
                var totalDragY = 0f
                detectVerticalDragGestures(
                    onDragStart = { totalDragY = 0f },
                    onVerticalDrag = { _, dragAmount ->
                        totalDragY += dragAmount
                        if (totalDragY < -32f) {
                            onDismiss()
                        }
                    },
                )
            },
    ) {
        Row(
            modifier = Modifier.padding(
                start = 10.dp,
                end = if (item.actionLabel != null || item.dismissible) 8.dp else 16.dp,
                top = 9.dp,
                bottom = 9.dp,
            ),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                modifier = Modifier
                    .size(26.dp)
                    .clip(CircleShape)
                    .background(badgeBgColor),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = icon,
                    contentDescription = null,
                    tint = accentColor,
                    modifier = Modifier.size(15.dp),
                )
            }
            Spacer(modifier = Modifier.width(10.dp))
            Text(
                text = item.message,
                style = MaterialTheme.typography.bodyMedium.copy(
                    fontWeight = FontWeight.Medium,
                ),
                color = contentColor,
                maxLines = 3,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f, fill = false),
            )
            val actionLabel = item.actionLabel
            if (!actionLabel.isNullOrBlank()) {
                Spacer(modifier = Modifier.width(6.dp))
                TextButton(onClick = onAction) {
                    Text(
                        text = actionLabel,
                        style = MaterialTheme.typography.labelLarge,
                        fontWeight = FontWeight.SemiBold,
                        color = accentColor,
                    )
                }
            } else if (item.dismissible) {
                Spacer(modifier = Modifier.width(4.dp))
                IconButton(
                    onClick = onDismiss,
                    modifier = Modifier.size(28.dp),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.Close,
                        contentDescription = "关闭提示",
                        tint = contentColor.copy(alpha = 0.55f),
                        modifier = Modifier.size(15.dp),
                    )
                }
            }
        }
    }
}

/**
 * 声明式状态反馈桥接组件：
 * - 在 [LocalAppFeedback] 作用域内自动将 `notice` / `error` 转发给全局顶部悬浮 [AppMessageHost]；
 * - 零内联占位，不再把下方列表顶开或来回跳动；
 * - 仅在脱离顶层壳层的独立预览场景下回退为简洁内联提示条。
 */
@Composable
fun FeedbackBanners(
    notice: String?,
    error: String?,
    onDismissNotice: () -> Unit,
    onDismissError: () -> Unit,
    modifier: Modifier = Modifier,
    autoDismissMs: Long = 2_200L,
) {
    val appFeedback = LocalAppFeedback.current
    if (appFeedback != null) {
        LaunchedEffect(notice) {
            val msg = notice?.trim()
            if (!msg.isNullOrEmpty()) {
                appFeedback.showSuccess(msg)
                onDismissNotice()
            }
        }
        LaunchedEffect(error) {
            val err = error?.trim()
            if (!err.isNullOrEmpty()) {
                appFeedback.showError(err)
                onDismissError()
            }
        }
        return
    }

    LaunchedEffect(notice) {
        if (notice != null) {
            delay(autoDismissMs)
            onDismissNotice()
        }
    }

    AnimatedVisibility(
        visible = notice != null,
        enter = fadeIn() + expandVertically(),
        exit = fadeOut() + shrinkVertically(),
    ) {
        notice?.let { msg ->
            Surface(
                shape = RoundedCornerShape(14.dp),
                color = MaterialTheme.colorScheme.inverseSurface,
                modifier = modifier
                    .fillMaxWidth()
                    .padding(bottom = 8.dp),
            ) {
                Row(
                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.CheckCircle,
                        contentDescription = null,
                        tint = MaterialTheme.colorScheme.inversePrimary,
                        modifier = Modifier.size(17.dp),
                    )
                    Text(
                        text = msg,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.inverseOnSurface,
                        modifier = Modifier.weight(1f),
                    )
                }
            }
        }
    }

    AnimatedVisibility(
        visible = error != null,
        enter = fadeIn() + expandVertically(),
        exit = fadeOut() + shrinkVertically(),
    ) {
        error?.let { err ->
            Surface(
                shape = RoundedCornerShape(14.dp),
                color = MaterialTheme.colorScheme.errorContainer.copy(alpha = 0.92f),
                border = BorderStroke(0.8.dp, MaterialTheme.colorScheme.error.copy(alpha = 0.28f)),
                modifier = modifier
                    .fillMaxWidth()
                    .padding(bottom = 8.dp),
            ) {
                Row(
                    modifier = Modifier.padding(start = 12.dp, end = 6.dp, top = 6.dp, bottom = 6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.ErrorOutline,
                        contentDescription = null,
                        tint = MaterialTheme.colorScheme.error,
                        modifier = Modifier.size(18.dp),
                    )
                    Text(
                        text = err,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onErrorContainer,
                        modifier = Modifier.weight(1f),
                    )
                    TextButton(onClick = onDismissError) {
                        Text("关闭")
                    }
                }
            }
        }
    }
}
