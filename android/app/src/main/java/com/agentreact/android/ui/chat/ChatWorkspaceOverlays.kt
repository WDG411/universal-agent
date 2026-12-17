package com.agentreact.android.ui.chat

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.MenuBook
import androidx.compose.material.icons.rounded.ErrorOutline
import androidx.compose.material3.Checkbox
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentreact.android.core.network.KnowledgeBaseItem
import com.agentreact.android.ui.theme.FlResizableLazyBox
import kotlinx.coroutines.flow.StateFlow

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun KnowledgeBaseMountSheet(
    knowledgeBases: List<KnowledgeBaseItem>,
    mountedKbIds: Set<String>,
    onToggleKb: (String) -> Unit,
    onDismiss: () -> Unit,
) {
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        containerColor = MaterialTheme.colorScheme.surfaceContainerLow,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .padding(horizontal = 20.dp, vertical = 8.dp),
        ) {
            Text(
                text = "挂载知识库到当前对话",
                style = MaterialTheme.typography.titleMedium,
                fontWeight = FontWeight.SemiBold,
            )
            Spacer(modifier = Modifier.height(4.dp))
            Text(
                text = "仅对当前对话生效，新建或切换对话时默认不挂载",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Spacer(modifier = Modifier.height(12.dp))
            if (knowledgeBases.isEmpty()) {
                Text(
                    text = "暂无可用知识库，请先在网页端或知识库页创建并入库文档",
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(vertical = 16.dp),
                )
            } else {
                FlResizableLazyBox(
                    minHeight = 140.dp,
                    defaultHeight = 280.dp,
                    maxHeight = 480.dp,
                    showFrame = false,
                    containerColor = MaterialTheme.colorScheme.surfaceContainerLow,
                    contentPadding = PaddingValues(vertical = 2.dp),
                    verticalArrangement = Arrangement.spacedBy(2.dp),
                ) {
                    items(knowledgeBases, key = { it.kbId }) { kb ->
                        val checked = kb.kbId in mountedKbIds
                        Surface(
                            shape = RoundedCornerShape(14.dp),
                            color = if (checked) {
                                MaterialTheme.colorScheme.primaryContainer.copy(alpha = 0.45f)
                            } else {
                                Color.Transparent
                            },
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(vertical = 2.dp)
                                .clip(RoundedCornerShape(14.dp))
                                .clickable { onToggleKb(kb.kbId) },
                        ) {
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(vertical = 8.dp, horizontal = 10.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Box(
                                    modifier = Modifier
                                        .size(36.dp)
                                        .clip(RoundedCornerShape(10.dp))
                                        .background(MaterialTheme.colorScheme.primaryContainer.copy(alpha = 0.7f)),
                                    contentAlignment = Alignment.Center,
                                ) {
                                    Icon(
                                        imageVector = Icons.AutoMirrored.Rounded.MenuBook,
                                        contentDescription = null,
                                        tint = MaterialTheme.colorScheme.primary,
                                        modifier = Modifier.size(18.dp),
                                    )
                                }
                                Spacer(modifier = Modifier.width(12.dp))
                                Column(modifier = Modifier.weight(1f)) {
                                    Text(
                                        text = kb.name,
                                        style = MaterialTheme.typography.bodyLarge,
                                        fontWeight = FontWeight.Medium,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                    Text(
                                        text = "${kb.readyDocCount} 份就绪文档 · 共 ${kb.documents.size} 份",
                                        style = MaterialTheme.typography.bodySmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                }
                                Checkbox(
                                    checked = checked,
                                    onCheckedChange = { onToggleKb(kb.kbId) },
                                )
                            }
                        }
                    }
                }
            }
            Spacer(modifier = Modifier.height(16.dp))
        }
    }
}

@Composable
internal fun ChatInspectorHost(
    visible: Boolean,
    threadId: String?,
    diagnosticTurnsFlow: StateFlow<Map<String, List<DiagnosticTurn>>>,
    liveStateJsonFlow: StateFlow<Map<String, String>>,
    isLoadingThreadState: Boolean,
    openTabs: List<InspectorBrowserTab>,
    activeTabId: String,
    onSelectTab: (String) -> Unit,
    onNewWebTab: () -> Unit,
    onUpdateWebTab: (tabId: String, url: String, title: String?) -> Unit,
    onCloseTab: (String) -> Unit,
    onRefreshState: () -> Unit,
    onDismiss: () -> Unit,
) {
    // 仅在 Inspector 打开时订阅诊断与状态流，避免常规流式输出期间触发额外重组
    val diagnosticTurns: List<DiagnosticTurn>
    val threadStateJson: String?
    if (visible) {
        val turnsByThread by diagnosticTurnsFlow.collectAsState()
        val stateJsonByThread by liveStateJsonFlow.collectAsState()
        diagnosticTurns = threadId?.let { turnsByThread[it] }.orEmpty()
        threadStateJson = threadId?.let { stateJsonByThread[it] }
    } else {
        diagnosticTurns = emptyList()
        threadStateJson = null
    }
    ChatInspectorDrawer(
        visible = visible,
        threadId = threadId,
        diagnosticTurns = diagnosticTurns,
        threadStateJson = threadStateJson,
        isLoadingThreadState = isLoadingThreadState,
        openTabs = openTabs,
        activeTabId = activeTabId,
        onSelectTab = onSelectTab,
        onNewWebTab = onNewWebTab,
        onUpdateWebTab = onUpdateWebTab,
        onCloseTab = onCloseTab,
        onRefreshState = onRefreshState,
        onDismiss = onDismiss,
    )
}

@Composable
internal fun ErrorBannerCard(message: String) {
    Surface(
        shape = RoundedCornerShape(16.dp),
        color = MaterialTheme.colorScheme.errorContainer,
        border = BorderStroke(0.8.dp, MaterialTheme.colorScheme.error.copy(alpha = 0.25f)),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 14.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Icon(
                imageVector = Icons.Rounded.ErrorOutline,
                contentDescription = null,
                tint = MaterialTheme.colorScheme.onErrorContainer,
                modifier = Modifier.size(18.dp),
            )
            Text(
                text = message,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onErrorContainer,
                modifier = Modifier.weight(1f),
            )
        }
    }
}
