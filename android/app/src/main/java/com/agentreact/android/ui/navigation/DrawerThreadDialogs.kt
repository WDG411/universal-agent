package com.agentreact.android.ui.navigation

import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.unit.dp
import com.agentreact.android.core.network.ChatThreadItem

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
        AlertDialog(
            onDismissRequest = onDismissDelete,
            title = { Text("删除会话") },
            text = { Text("确认删除「${target.title.ifBlank { "未命名对话" }}」？此操作不可撤销") },
            confirmButton = {
                TextButton(
                    onClick = {
                        onConfirmDelete(target.threadId)
                        onDismissDelete()
                    },
                ) { Text("删除", color = MaterialTheme.colorScheme.error) }
            },
            dismissButton = {
                TextButton(onClick = onDismissDelete) { Text("取消") }
            },
        )
    }

    if (confirmBatchDelete) {
        AlertDialog(
            onDismissRequest = onDismissBatchDelete,
            title = { Text("批量删除会话") },
            text = { Text("确认删除已选中的 $selectedCount 个历史会话？此操作不可撤销") },
            confirmButton = {
                TextButton(onClick = onConfirmBatchDelete) {
                    Text("删除", color = MaterialTheme.colorScheme.error)
                }
            },
            dismissButton = {
                TextButton(onClick = onDismissBatchDelete) { Text("取消") }
            },
        )
    }
}
