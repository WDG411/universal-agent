package com.agentreact.android.ui.theme

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.CheckCircle
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.ErrorOutline
import androidx.compose.material.icons.rounded.Info
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.SnackbarResult
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * 共享异步操作状态：供知识库、模型控制台与系统控制台复用，
 * 成功提示与报错通过统一全局 Material 3 悬浮 Snackbar 呈现，不挤压页面布局。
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

@Stable
class AppFeedbackController(
    private val scope: CoroutineScope,
) {
    val snackbarHostState: SnackbarHostState = SnackbarHostState()
    var currentTone by mutableStateOf(AppFeedbackTone.SUCCESS)
        private set

    private var activeJob: Job? = null

    fun show(
        message: String,
        tone: AppFeedbackTone = AppFeedbackTone.SUCCESS,
        actionLabel: String? = null,
        duration: SnackbarDuration = if (tone == AppFeedbackTone.ERROR) {
            SnackbarDuration.Long
        } else {
            SnackbarDuration.Short
        },
        onAction: (() -> Unit)? = null,
    ) {
        val text = message.trim()
        if (text.isEmpty()) return
        activeJob?.cancel()
        snackbarHostState.currentSnackbarData?.dismiss()
        currentTone = tone
        activeJob = scope.launch {
            val result = snackbarHostState.showSnackbar(
                message = text,
                actionLabel = actionLabel,
                withDismissAction = tone == AppFeedbackTone.ERROR && actionLabel == null,
                duration = duration,
            )
            if (result == SnackbarResult.ActionPerformed) {
                onAction?.invoke()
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
            duration = SnackbarDuration.Short,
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
            duration = if (actionLabel != null) SnackbarDuration.Long else SnackbarDuration.Short,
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
            duration = SnackbarDuration.Long,
            onAction = onAction,
        )
    }

    fun dismiss() {
        activeJob?.cancel()
        snackbarHostState.currentSnackbarData?.dismiss()
    }
}

@Composable
fun rememberAppFeedbackController(): AppFeedbackController {
    val scope = rememberCoroutineScope()
    return remember(scope) { AppFeedbackController(scope) }
}

val LocalAppFeedback = staticCompositionLocalOf<AppFeedbackController?> { null }

/**
 * 全应用统一的 Material 3 悬浮消息提示宿主：
 * - 使用原生 [SnackbarHost] 管理动画、排队与自动消失；
 * - 悬浮覆盖于页面底部，绝不挤压或抖动页面内容；
 * - 按语义区分成功、提示与报错样式，支持可选快捷操作按钮。
 */
@Composable
fun AppSnackbarHost(
    controller: AppFeedbackController,
    modifier: Modifier = Modifier,
    applySystemBarPadding: Boolean = true,
) {
    val baseModifier = if (applySystemBarPadding) {
        modifier
            .navigationBarsPadding()
            .imePadding()
            .padding(horizontal = 16.dp, vertical = 12.dp)
    } else {
        modifier.padding(horizontal = 16.dp, vertical = 10.dp)
    }

    SnackbarHost(
        hostState = controller.snackbarHostState,
        modifier = baseModifier,
    ) { data ->
        val tone = controller.currentTone
        val isError = tone == AppFeedbackTone.ERROR
        val containerColor = if (isError) {
            MaterialTheme.colorScheme.errorContainer
        } else {
            MaterialTheme.colorScheme.inverseSurface
        }
        val contentColor = if (isError) {
            MaterialTheme.colorScheme.onErrorContainer
        } else {
            MaterialTheme.colorScheme.inverseOnSurface
        }
        val icon = when (tone) {
            AppFeedbackTone.SUCCESS -> Icons.Rounded.CheckCircle
            AppFeedbackTone.INFO -> Icons.Rounded.Info
            AppFeedbackTone.ERROR -> Icons.Rounded.ErrorOutline
        }
        val iconTint = when (tone) {
            AppFeedbackTone.SUCCESS -> MaterialTheme.colorScheme.inversePrimary
            AppFeedbackTone.INFO -> MaterialTheme.colorScheme.inversePrimary
            AppFeedbackTone.ERROR -> MaterialTheme.colorScheme.error
        }

        Surface(
            shape = RoundedCornerShape(16.dp),
            color = containerColor,
            contentColor = contentColor,
            shadowElevation = 6.dp,
            tonalElevation = 2.dp,
            border = if (isError) {
                BorderStroke(0.8.dp, MaterialTheme.colorScheme.error.copy(alpha = 0.28f))
            } else {
                null
            },
            modifier = Modifier
                .widthIn(max = 520.dp)
                .fillMaxWidth(),
        ) {
            Row(
                modifier = Modifier.padding(
                    start = 14.dp,
                    end = if (data.visuals.actionLabel != null || data.visuals.withDismissAction) 6.dp else 14.dp,
                    top = 10.dp,
                    bottom = 10.dp,
                ),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(
                    imageVector = icon,
                    contentDescription = null,
                    tint = iconTint,
                    modifier = Modifier.size(18.dp),
                )
                Spacer(modifier = Modifier.width(10.dp))
                Text(
                    text = data.visuals.message,
                    style = MaterialTheme.typography.bodyMedium,
                    color = contentColor,
                    maxLines = 3,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                val actionLabel = data.visuals.actionLabel
                if (!actionLabel.isNullOrBlank()) {
                    Spacer(modifier = Modifier.width(4.dp))
                    TextButton(onClick = { data.performAction() }) {
                        Text(
                            text = actionLabel,
                            style = MaterialTheme.typography.labelLarge,
                            fontWeight = FontWeight.SemiBold,
                            color = if (isError) {
                                MaterialTheme.colorScheme.error
                            } else {
                                MaterialTheme.colorScheme.inversePrimary
                            },
                        )
                    }
                } else if (data.visuals.withDismissAction) {
                    IconButton(
                        onClick = { data.dismiss() },
                        modifier = Modifier.size(32.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Close,
                            contentDescription = "关闭提示",
                            tint = contentColor.copy(alpha = 0.8f),
                            modifier = Modifier.size(16.dp),
                        )
                    }
                }
            }
        }
    }
}

/**
 * 声明式状态反馈桥接组件：
 * - 在 [LocalAppFeedback] 作用域内自动将 `notice` / `error` 转发给全局 Material 3 悬浮 [AppSnackbarHost]；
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
