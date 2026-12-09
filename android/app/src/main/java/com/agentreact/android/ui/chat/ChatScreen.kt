package com.agentreact.android.ui.chat

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.Call
import androidx.compose.material.icons.rounded.ChatBubbleOutline
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material3.ExtendedFloatingActionButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentreact.android.core.network.ChatThreadItem
import com.agentreact.android.ui.theme.FlSectionHeader
import com.agentreact.android.ui.theme.FlStatusPill
import com.agentreact.android.ui.theme.FlTonalCard

@Composable
fun ChatScreen(
    loggedIn: Boolean,
    threads: List<ChatThreadItem>,
    selectedThreadId: String?,
    transportLabel: String,
    voiceLabel: String,
    onSelectThread: (String) -> Unit,
    onCreateThread: () -> Unit,
    onRefresh: () -> Unit,
    onStartVoiceCall: (threadId: String?) -> Unit,
) {
    Scaffold(
        containerColor = MaterialTheme.colorScheme.background,
        floatingActionButton = {
            if (loggedIn) {
                ExtendedFloatingActionButton(
                    onClick = { onStartVoiceCall(selectedThreadId) },
                    icon = { Icon(Icons.Rounded.Call, contentDescription = null) },
                    text = { Text("实时语音通话") },
                    containerColor = MaterialTheme.colorScheme.primaryContainer,
                    contentColor = MaterialTheme.colorScheme.onPrimaryContainer,
                )
            }
        },
    ) { innerPadding ->
        LazyColumn(
            modifier = Modifier
                .fillMaxSize()
                .padding(innerPadding),
            contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 12.dp, bottom = 96.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            item {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = "对话",
                        style = MaterialTheme.typography.headlineMedium,
                        fontWeight = FontWeight.Bold,
                    )
                    Row {
                        IconButton(onClick = onRefresh) {
                            Icon(Icons.Rounded.Refresh, contentDescription = "刷新会话")
                        }
                        IconButton(onClick = onCreateThread, enabled = loggedIn) {
                            Icon(Icons.Rounded.Add, contentDescription = "新建会话")
                        }
                    }
                }
            }

            // FlClash 风格顶部概览状态卡片
            item {
                FlTonalCard(
                    modifier = Modifier.fillMaxWidth(),
                    containerColor = MaterialTheme.colorScheme.primaryContainer.copy(alpha = 0.45f),
                    onClick = { if (loggedIn) onStartVoiceCall(selectedThreadId) },
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Column(modifier = Modifier.weight(1f)) {
                            Text(
                                text = if (loggedIn) "语音引擎就绪" else "请先在「设置」登录账号",
                                style = MaterialTheme.typography.titleMedium,
                                fontWeight = FontWeight.SemiBold,
                            )
                            Spacer(modifier = Modifier.height(4.dp))
                            Text(
                                text = "硬件 AEC 回声消除 · 两层语义打断 · 息屏保活",
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                        Spacer(modifier = Modifier.width(8.dp))
                        FlStatusPill(text = transportLabel)
                    }
                    Spacer(modifier = Modifier.height(10.dp))
                    FlStatusPill(text = "当前音色：$voiceLabel")
                }
            }

            item {
                FlSectionHeader(title = "最近会话")
            }

            if (!loggedIn) {
                item {
                    FlTonalCard(modifier = Modifier.fillMaxWidth()) {
                        Text(
                            text = "尚未连接后端账号",
                            style = MaterialTheme.typography.titleSmall,
                            fontWeight = FontWeight.SemiBold,
                        )
                        Spacer(modifier = Modifier.height(4.dp))
                        Text(
                            text = "前往底部「设置」填写服务器地址并登录，即可同步历史会话并发起实时语音通话。",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
            } else if (threads.isEmpty()) {
                item {
                    FlTonalCard(modifier = Modifier.fillMaxWidth()) {
                        Text(
                            text = "暂无会话记录",
                            style = MaterialTheme.typography.titleSmall,
                        )
                        Spacer(modifier = Modifier.height(4.dp))
                        Text(
                            text = "直接点击右下角「实时语音通话」，系统会自动创建新会话并保存全部语音记录。",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
            } else {
                items(threads, key = { it.threadId }) { thread ->
                    val selected = thread.threadId == selectedThreadId
                    FlTonalCard(
                        modifier = Modifier.fillMaxWidth(),
                        containerColor = if (selected) {
                            MaterialTheme.colorScheme.secondaryContainer.copy(alpha = 0.7f)
                        } else {
                            MaterialTheme.colorScheme.surfaceContainerLow
                        },
                        onClick = { onSelectThread(thread.threadId) },
                    ) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Icon(
                                imageVector = Icons.Rounded.ChatBubbleOutline,
                                contentDescription = null,
                                tint = MaterialTheme.colorScheme.primary,
                                modifier = Modifier.size(20.dp),
                            )
                            Spacer(modifier = Modifier.width(12.dp))
                            Column(modifier = Modifier.weight(1f)) {
                                Text(
                                    text = thread.title.ifBlank { "未命名对话" },
                                    style = MaterialTheme.typography.bodyLarge,
                                    fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                                if (thread.updatedAt.isNotBlank()) {
                                    Text(
                                        text = thread.updatedAt,
                                        style = MaterialTheme.typography.bodySmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                        maxLines = 1,
                                    )
                                }
                            }
                            IconButton(onClick = { onStartVoiceCall(thread.threadId) }) {
                                Icon(
                                    imageVector = Icons.Rounded.Call,
                                    contentDescription = "进入此会话语音通话",
                                    tint = MaterialTheme.colorScheme.primary,
                                )
                            }
                        }
                    }
                }
            }
        }
    }
}
