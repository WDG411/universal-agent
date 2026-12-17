package com.agentreact.android.ui.theme

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.DeleteOutline
import androidx.compose.material.icons.rounded.WarningAmber
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.SheetValue
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

/**
 * 全应用统一的紧凑标签胶囊（替代各业务页重复手写的 `AssetTagPill` / `ContactMiniTag`）。
 */
@Composable
fun FlTagPill(
    text: String,
    modifier: Modifier = Modifier,
    highlight: Boolean = false,
) {
    Surface(
        shape = RoundedCornerShape(6.dp),
        color = if (highlight) {
            MaterialTheme.colorScheme.primaryContainer
        } else {
            MaterialTheme.colorScheme.secondaryContainer
        },
        modifier = modifier,
    ) {
        Text(
            text = text,
            style = MaterialTheme.typography.labelSmall,
            color = if (highlight) {
                MaterialTheme.colorScheme.onPrimaryContainer
            } else {
                MaterialTheme.colorScheme.onSecondaryContainer
            },
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.padding(horizontal = 7.dp, vertical = 2.dp),
        )
    }
}

/**
 * 全应用统一的 Material 3 确认弹窗：
 * - 支持破坏性操作（删除/注销等）自动匹配警示图标与错误色按钮；
 * - 统一按钮排布、加载态禁用与圆角层级。
 */
@Composable
fun FlConfirmDialog(
    title: String,
    message: String,
    onDismiss: () -> Unit,
    onConfirm: () -> Unit,
    confirmLabel: String = "确认",
    dismissLabel: String = "取消",
    destructive: Boolean = false,
    busy: Boolean = false,
    icon: ImageVector? = if (destructive) Icons.Rounded.DeleteOutline else null,
) {
    AlertDialog(
        onDismissRequest = { if (!busy) onDismiss() },
        icon = icon?.let { vec ->
            {
                Icon(
                    imageVector = vec,
                    contentDescription = null,
                    tint = if (destructive) {
                        MaterialTheme.colorScheme.error
                    } else {
                        MaterialTheme.colorScheme.primary
                    },
                )
            }
        },
        title = {
            Text(
                text = title,
                fontWeight = FontWeight.SemiBold,
            )
        },
        text = {
            Text(
                text = message,
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        },
        confirmButton = {
            if (destructive) {
                TextButton(
                    enabled = !busy,
                    onClick = onConfirm,
                    colors = ButtonDefaults.textButtonColors(
                        contentColor = MaterialTheme.colorScheme.error,
                    ),
                ) {
                    Text(confirmLabel, fontWeight = FontWeight.SemiBold)
                }
            } else {
                TextButton(
                    enabled = !busy,
                    onClick = onConfirm,
                ) {
                    Text(confirmLabel, fontWeight = FontWeight.SemiBold)
                }
            }
        },
        dismissButton = {
            TextButton(
                enabled = !busy,
                onClick = onDismiss,
            ) {
                Text(dismissLabel)
            }
        },
    )
}

/**
 * 全应用统一的 Material 3 表单底部抽屉（`ModalBottomSheet`）：
 * - 替代拥挤的 `AlertDialog` 表单，自带 `imePadding()` 软键盘避让与独立滚动区域；
 * - 内置未保存修改保护（`hasUnsavedChanges = true` 时，误滑或点外部遮罩会二次确认而非直接丢失输入）；
 * - 底部提供固定取消/提交操作栏，提交按钮支持加载指示器。
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun FlFormSheet(
    title: String,
    onDismiss: () -> Unit,
    onConfirm: () -> Unit,
    subtitle: String? = null,
    icon: ImageVector? = null,
    confirmLabel: String = "保存",
    dismissLabel: String = "取消",
    confirmEnabled: Boolean = true,
    busy: Boolean = false,
    hasUnsavedChanges: Boolean = false,
    content: @Composable ColumnScope.() -> Unit,
) {
    var showDiscardConfirm by remember { mutableStateOf(false) }

    fun requestClose() {
        if (busy) return
        if (hasUnsavedChanges) {
            showDiscardConfirm = true
        } else {
            onDismiss()
        }
    }

    val sheetState = rememberModalBottomSheetState(
        skipPartiallyExpanded = true,
        confirmValueChange = { target ->
            if (target == SheetValue.Hidden) {
                if (busy) {
                    false
                } else if (hasUnsavedChanges) {
                    showDiscardConfirm = true
                    false
                } else {
                    true
                }
            } else {
                true
            }
        },
    )

    ModalBottomSheet(
        onDismissRequest = ::requestClose,
        sheetState = sheetState,
        containerColor = LocalSemanticColors.current.cardSurface,
        shape = RoundedCornerShape(topStart = 28.dp, topEnd = 28.dp),
    ) {
        Box(modifier = Modifier.fillMaxWidth()) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .navigationBarsPadding()
                    .imePadding()
                    .padding(horizontal = 20.dp),
            ) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(bottom = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                if (icon != null) {
                    Surface(
                        shape = CircleShape,
                        color = MaterialTheme.colorScheme.primaryContainer,
                        modifier = Modifier.size(36.dp),
                    ) {
                        Box(contentAlignment = Alignment.Center) {
                            Icon(
                                imageVector = icon,
                                contentDescription = null,
                                tint = MaterialTheme.colorScheme.onPrimaryContainer,
                                modifier = Modifier.size(18.dp),
                            )
                        }
                    }
                    Spacer(modifier = Modifier.width(10.dp))
                }
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = title,
                        style = MaterialTheme.typography.titleMedium,
                        fontWeight = FontWeight.Bold,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    if (!subtitle.isNullOrBlank()) {
                        Text(
                            text = subtitle,
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
                IconButton(
                    onClick = ::requestClose,
                    enabled = !busy,
                    modifier = Modifier.size(32.dp),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.Close,
                        contentDescription = "关闭",
                        modifier = Modifier.size(18.dp),
                    )
                }
            }

            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f))

            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .weight(1f, fill = false)
                    .verticalScroll(rememberScrollState())
                    .padding(vertical = 12.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
                content = content,
            )

            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f))

            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(top = 12.dp, bottom = 14.dp),
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                OutlinedButton(
                    onClick = ::requestClose,
                    enabled = !busy,
                    shape = FlPillShape,
                    modifier = Modifier
                        .weight(1f)
                        .height(44.dp),
                ) {
                    Text(dismissLabel)
                }
                Button(
                    onClick = onConfirm,
                    enabled = !busy && confirmEnabled,
                    shape = FlPillShape,
                    modifier = Modifier
                        .weight(1.4f)
                        .height(44.dp),
                ) {
                    if (busy) {
                        CircularProgressIndicator(
                            modifier = Modifier.size(16.dp),
                            strokeWidth = 2.dp,
                            color = MaterialTheme.colorScheme.onPrimary,
                        )
                        Spacer(modifier = Modifier.width(6.dp))
                    }
                    Text(confirmLabel, fontWeight = FontWeight.SemiBold)
                }
            }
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

    if (showDiscardConfirm) {
        FlConfirmDialog(
            title = "放弃未保存的修改？",
            message = "当前表单有尚未保存的内容，关闭后将不会保留这些更改。",
            confirmLabel = "放弃修改",
            dismissLabel = "继续编辑",
            destructive = true,
            icon = Icons.Rounded.WarningAmber,
            onDismiss = { showDiscardConfirm = false },
            onConfirm = {
                showDiscardConfirm = false
                onDismiss()
            },
        )
    }
}
