package com.agentreact.android.ui.navigation

import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.unit.dp
import com.agentreact.android.core.network.ChatThreadItem
import com.agentreact.android.ui.theme.FlConfirmDialog

@Composable
internal fun DrawerThreadDialogs(
    renamingThread: ChatThreadItem?,
    renameDraft: String,
    onRenameDraftChange: (String) -> Unit,
    onConfirmRename: (threadId: String, title: String) -> Unit,
    onDismissRename: () -> Unit,
    deletingThread: ChatThreadItem?,
    onConfirmDelete: (threadId: String) -> Unit,
    onDismissDelete: () -> Unit,
    confirmBatchDelete: Boolean,
    selectedCount: Int,
    onConfirmBatchDelete: () -> Unit,
    onDismissBatchDelete: () -> Unit,
) {
    renamingThread?.let { target ->
        AlertDialog(
            onDismissRequest = onDismissRename,
            title = { Text("重命名会话") },
            text = {
                OutlinedTextField(
                    value = renameDraft,
                    onValueChange = onRenameDraftChange,
                    singleLine = true,
                    shape = RoundedCornerShape(14.dp),
                    label = { Text("会话标题") },
                )
            },
            confirmButton = {
                TextButton(
                    onClick = {
                        val trimmed = renameDraft.trim()
                        if (trimmed.isNotEmpty()) onConfirmRename(target.threadId, trimmed)
                        onDismissRename()
                    },
                ) { Text("保存") }
            },
            dismissButton = {
                TextButton(onClick = onDismissRename) { Text("取消") }
            },
        )
    }

    deletingThread?.let { target ->
        FlConfirmDialog(
            title = "删除会话",
            message = "确认删除「${target.title.ifBlank { "未命名对话" }}」？此操作不可撤销。",
            confirmLabel = "删除",
            destructive = true,
            onDismiss = onDismissDelete,
            onConfirm = {
                onConfirmDelete(target.threadId)
                onDismissDelete()
            },
        )
    }

    if (confirmBatchDelete) {
        FlConfirmDialog(
            title = "批量删除会话",
            message = "确认删除已选中的 $selectedCount 个历史会话？此操作不可撤销。",
            confirmLabel = "删除",
            destructive = true,
            onDismiss = onDismissBatchDelete,
            onConfirm = onConfirmBatchDelete,
        )
    }
}
