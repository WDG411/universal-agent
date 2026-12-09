package com.agentreact.android.ui.chat

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.automirrored.rounded.MenuBook
import androidx.compose.material.icons.rounded.Campaign
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.ChevronLeft
import androidx.compose.material.icons.rounded.ChevronRight
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Info
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material.icons.rounded.WarningAmber
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentreact.android.core.network.AnnouncementItem
import com.agentreact.android.core.network.KnowledgeSourceItem
import com.agentreact.android.core.network.ModelMetaResponse
import com.agentreact.android.core.network.ModelRoleOption

data class OrderedCitation(
    val number: Int,
    val cited: Boolean,
    val source: KnowledgeSourceItem,
    val kbName: String?,
)

data class TurnCitations(
    val items: List<OrderedCitation>,
    val numberById: Map<String, Int>,
)

private val CITATION_HREF_RE = Regex("""#source-([a-zA-Z0-9_-]+)""")

fun buildTurnCitations(
    answerText: String,
    sources: List<KnowledgeSourceItem>,
    kbNameMap: Map<String, String>,
): TurnCitations {
    if (sources.isEmpty()) return TurnCitations(emptyList(), emptyMap())
    val byId = LinkedHashMap<String, KnowledgeSourceItem>()
    for (src in sources) {
        if (src.parentId.isNotBlank()) {
            byId[src.parentId] = src
        }
    }
    if (byId.isEmpty()) return TurnCitations(emptyList(), emptyMap())

    val orderedIds = mutableListOf<String>()
    val citedSet = mutableSetOf<String>()
    for (match in CITATION_HREF_RE.findAll(answerText)) {
        val id = match.groupValues[1]
        if (id in byId && citedSet.add(id)) {
            orderedIds.add(id)
        }
    }
    for (id in byId.keys) {
        if (id !in citedSet) orderedIds.add(id)
    }

    val items = mutableListOf<OrderedCitation>()
    val numberById = mutableMapOf<String, Int>()
    orderedIds.forEachIndexed { idx, id ->
        val src = byId[id] ?: return@forEachIndexed
        val number = idx + 1
        numberById[id] = number
        items.add(
            OrderedCitation(
                number = number,
                cited = id in citedSet,
                source = src,
                kbName = kbNameMap[src.kbId],
            ),
        )
    }
    return TurnCitations(items, numberById)
}

fun formatElapsedMs(milliseconds: Long): String {
    if (milliseconds < 1000L) return "不到 1 秒"
    val total = milliseconds / 1000L
    val minutes = total / 60L
    val seconds = total % 60L
    return if (minutes > 0L) "${minutes} 分 ${seconds} 秒" else "${seconds} 秒"
}

/**
 * 工作台顶部紧凑系统公告条：对齐网页端 AnnouncementBanner，支持多条切换、详情查看与已读忽略。
 */
@Composable
fun AnnouncementBannerStrip(
    announcements: List<AnnouncementItem>,
    dismissedKeys: Set<String>,
    onDismiss: (key: String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val visible = remember(announcements, dismissedKeys) {
        announcements.filter { item -> "${item.id}:${item.updatedAt}" !in dismissedKeys }
    }
    if (visible.isEmpty()) return

    var activeIndex by remember(visible.size) { mutableIntStateOf(0) }
    var detailItem by remember { mutableStateOf<AnnouncementItem?>(null) }

    val safeIndex = activeIndex % visible.size
    val current = visible[safeIndex]

    val (levelLabel, containerColor, contentColor, levelIcon) = when (current.level) {
        "important" -> Quadruple(
            "重要公告",
            MaterialTheme.colorScheme.errorContainer.copy(alpha = 0.85f),
            MaterialTheme.colorScheme.onErrorContainer,
            Icons.Rounded.Campaign,
        )
        "warning" -> Quadruple(
            "维护提醒",
            MaterialTheme.colorScheme.tertiaryContainer.copy(alpha = 0.85f),
            MaterialTheme.colorScheme.onTertiaryContainer,
            Icons.Rounded.WarningAmber,
        )
        else -> Quadruple(
            "系统通知",
            MaterialTheme.colorScheme.primaryContainer.copy(alpha = 0.65f),
            MaterialTheme.colorScheme.onPrimaryContainer,
            Icons.Rounded.Info,
        )
    }

    Surface(
        shape = RoundedCornerShape(14.dp),
        color = containerColor,
        modifier = modifier
            .fillMaxWidth()
            .padding(horizontal = 12.dp, vertical = 4.dp)
            .clip(RoundedCornerShape(14.dp))
            .clickable { detailItem = current },
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(start = 10.dp, end = 4.dp, top = 6.dp, bottom = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Icon(
                imageVector = levelIcon,
                contentDescription = null,
                tint = contentColor,
                modifier = Modifier.size(16.dp),
            )
            Text(
                text = levelLabel,
                style = MaterialTheme.typography.labelSmall,
                fontWeight = FontWeight.SemiBold,
                color = contentColor,
                maxLines = 1,
            )
            Text(
                text = current.title,
                style = MaterialTheme.typography.labelMedium,
                fontWeight = FontWeight.Medium,
                color = contentColor,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
            if (visible.size > 1) {
                IconButton(
                    onClick = { activeIndex = (safeIndex - 1 + visible.size) % visible.size },
                    modifier = Modifier.size(24.dp),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.ChevronLeft,
                        contentDescription = "上一条公告",
                        tint = contentColor,
                        modifier = Modifier.size(16.dp),
                    )
                }
                Text(
                    text = "${safeIndex + 1}/${visible.size}",
                    style = MaterialTheme.typography.labelSmall,
                    fontFamily = FontFamily.Monospace,
                    color = contentColor,
                )
                IconButton(
                    onClick = { activeIndex = (safeIndex + 1) % visible.size },
                    modifier = Modifier.size(24.dp),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.ChevronRight,
                        contentDescription = "下一条公告",
                        tint = contentColor,
                        modifier = Modifier.size(16.dp),
                    )
                }
            }
            IconButton(
                onClick = { onDismiss("${current.id}:${current.updatedAt}") },
                modifier = Modifier.size(26.dp),
            ) {
                Icon(
                    imageVector = Icons.Rounded.Close,
                    contentDescription = "不再提示此公告",
                    tint = contentColor,
                    modifier = Modifier.size(15.dp),
                )
            }
        }
    }

    detailItem?.let { item ->
        AlertDialog(
            onDismissRequest = { detailItem = null },
            title = { Text(item.title, style = MaterialTheme.typography.titleMedium) },
            text = {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(max = 320.dp)
                        .verticalScroll(rememberScrollState()),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Text(
                        text = item.content,
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurface,
                    )
                }
            },
            dismissButton = {
                TextButton(onClick = { detailItem = null }) {
                    Text("稍后再看")
                }
            },
            confirmButton = {
                TextButton(
                    onClick = {
                        onDismiss("${item.id}:${item.updatedAt}")
                        detailItem = null
                    },
                ) {
                    Text("已知晓，不再提示")
                }
            },
        )
    }
}

private data class Quadruple<A, B, C, D>(val first: A, val second: B, val third: C, val fourth: D)

/**
 * 按职责配置模型底部抽屉：对齐网页端 RoleModelSelector，移动端采用两级底部抽屉 + 长列表搜索。
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun RoleModelPickerSheet(
    catalog: ModelMetaResponse?,
    selectedModels: Map<String, String>,
    isStreaming: Boolean,
    onSelectModel: (role: String, modelId: String?) -> Unit,
    onClearAll: () -> Unit,
    onDismiss: () -> Unit,
) {
    val roles = remember(catalog) {
        catalog?.roleOptions?.filter { it.models.isNotEmpty() }.orEmpty()
    }
    var activeRoleKey by remember { mutableStateOf<String?>(null) }
    var searchQuery by remember { mutableStateOf("") }

    val activeRole = remember(roles, activeRoleKey) {
        roles.find { it.role == activeRoleKey }
    }
    fun labelFor(id: String): String = catalog?.modelLabels?.get(id)?.takeIf { it.isNotBlank() } ?: id
    fun defaultLabelFor(opt: ModelRoleOption): String = when (opt.kind) {
        "embedding" -> "按索引匹配"
        "rerank" -> "跟随知识库"
        else -> opt.defaultModel.takeIf { it.isNotBlank() }?.let(::labelFor) ?: "默认模型"
    }

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        containerColor = MaterialTheme.colorScheme.surfaceContainerLow,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .padding(horizontal = 20.dp)
                .padding(bottom = 20.dp),
        ) {
            if (activeRole == null) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = "模型配置",
                        style = MaterialTheme.typography.titleMedium,
                        fontWeight = FontWeight.SemiBold,
                        modifier = Modifier.weight(1f),
                    )
                    if (selectedModels.isNotEmpty()) {
                        TextButton(onClick = onClearAll) {
                            Text("恢复默认")
                        }
                    }
                }
                if (isStreaming) {
                    Text(
                        text = "变更将在下一条消息生效",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    Spacer(modifier = Modifier.height(6.dp))
                }
                Spacer(modifier = Modifier.height(8.dp))

                if (roles.isEmpty()) {
                    Text(
                        text = "暂无可切换的模型目录，当前使用服务端默认模型",
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.padding(vertical = 16.dp),
                    )
                } else {
                    val groups = listOf("graph" to "对话流程", "knowledge" to "知识库")
                    LazyColumn(
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(max = 400.dp),
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        groups.forEach { (groupId, groupLabel) ->
                            val groupRoles = roles.filter { it.group == groupId }
                            if (groupRoles.isNotEmpty()) {
                                item(key = "hdr_$groupId") {
                                    Text(
                                        text = groupLabel,
                                        style = MaterialTheme.typography.labelMedium,
                                        fontWeight = FontWeight.SemiBold,
                                        color = MaterialTheme.colorScheme.primary,
                                        modifier = Modifier.padding(top = 4.dp, bottom = 2.dp),
                                    )
                                }
                                items(groupRoles, key = { it.role }) { roleOpt ->
                                    val overrideId = selectedModels[roleOpt.role]
                                    val currentText = overrideId?.let(::labelFor) ?: defaultLabelFor(roleOpt)
                                    val hasOverride = !overrideId.isNullOrBlank()
                                    Surface(
                                        shape = RoundedCornerShape(16.dp),
                                        color = if (hasOverride) {
                                            MaterialTheme.colorScheme.primaryContainer.copy(alpha = 0.5f)
                                        } else {
                                            MaterialTheme.colorScheme.surfaceContainer
                                        },
                                        modifier = Modifier
                                            .fillMaxWidth()
                                            .clip(RoundedCornerShape(16.dp))
                                            .clickable {
                                                searchQuery = ""
                                                activeRoleKey = roleOpt.role
                                            },
                                    ) {
                                        Row(
                                            modifier = Modifier
                                                .fillMaxWidth()
                                                .padding(horizontal = 14.dp, vertical = 12.dp),
                                            verticalAlignment = Alignment.CenterVertically,
                                        ) {
                                            Text(
                                                text = roleOpt.label,
                                                style = MaterialTheme.typography.bodyMedium,
                                                fontWeight = FontWeight.Medium,
                                                color = MaterialTheme.colorScheme.onSurface,
                                            )
                                            Spacer(modifier = Modifier.width(12.dp))
                                            Text(
                                                text = currentText,
                                                style = MaterialTheme.typography.bodySmall,
                                                color = if (hasOverride) {
                                                    MaterialTheme.colorScheme.primary
                                                } else {
                                                    MaterialTheme.colorScheme.onSurfaceVariant
                                                },
                                                maxLines = 1,
                                                overflow = TextOverflow.Ellipsis,
                                                modifier = Modifier.weight(1f),
                                            )
                                            Icon(
                                                imageVector = Icons.Rounded.ChevronRight,
                                                contentDescription = null,
                                                tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                                modifier = Modifier.size(18.dp),
                                            )
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            } else {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    IconButton(
                        onClick = { activeRoleKey = null },
                        modifier = Modifier.size(34.dp),
                    ) {
                        Icon(Icons.AutoMirrored.Rounded.ArrowBack, contentDescription = "返回职责列表")
                    }
                    Spacer(modifier = Modifier.width(4.dp))
                    Text(
                        text = activeRole.label,
                        style = MaterialTheme.typography.titleMedium,
                        fontWeight = FontWeight.SemiBold,
                        modifier = Modifier.weight(1f),
                    )
                    if (selectedModels.containsKey(activeRole.role)) {
                        TextButton(
                            onClick = {
                                onSelectModel(activeRole.role, null)
                                activeRoleKey = null
                            },
                        ) {
                            Text("恢复默认")
                        }
                    }
                }

                if (activeRole.models.size > 8) {
                    Spacer(modifier = Modifier.height(6.dp))
                    Surface(
                        shape = RoundedCornerShape(999.dp),
                        color = MaterialTheme.colorScheme.surfaceContainerHigh,
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(40.dp),
                    ) {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(horizontal = 12.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Icon(
                                imageVector = Icons.Rounded.Search,
                                contentDescription = null,
                                tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                modifier = Modifier.size(17.dp),
                            )
                            Spacer(modifier = Modifier.width(8.dp))
                            Box(
                                modifier = Modifier.weight(1f),
                                contentAlignment = Alignment.CenterStart,
                            ) {
                                if (searchQuery.isEmpty()) {
                                    Text(
                                        text = "搜索候选模型…",
                                        style = MaterialTheme.typography.bodySmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.75f),
                                    )
                                }
                                BasicTextField(
                                    value = searchQuery,
                                    onValueChange = { searchQuery = it },
                                    singleLine = true,
                                    textStyle = MaterialTheme.typography.bodySmall.copy(
                                        color = MaterialTheme.colorScheme.onSurface,
                                    ),
                                    cursorBrush = SolidColor(MaterialTheme.colorScheme.primary),
                                    modifier = Modifier.fillMaxWidth(),
                                )
                            }
                            if (searchQuery.isNotEmpty()) {
                                IconButton(
                                    onClick = { searchQuery = "" },
                                    modifier = Modifier.size(24.dp),
                                ) {
                                    Icon(
                                        imageVector = Icons.Rounded.Close,
                                        contentDescription = "清空搜索",
                                        modifier = Modifier.size(15.dp),
                                    )
                                }
                            }
                        }
                    }
                }

                Spacer(modifier = Modifier.height(10.dp))
                val q = searchQuery.trim().lowercase()
                val filtered = if (q.isEmpty()) {
                    activeRole.models
                } else {
                    activeRole.models.filter { labelFor(it).lowercase().contains(q) }
                }
                val currentModelId = selectedModels[activeRole.role]

                LazyColumn(
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(max = 360.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    if (filtered.isEmpty()) {
                        item {
                            Text(
                                text = "无匹配模型",
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                modifier = Modifier.padding(vertical = 16.dp),
                            )
                        }
                    } else {
                        items(filtered, key = { it }) { modelId ->
                            val isSelected = currentModelId == modelId ||
                                (currentModelId == null && modelId == activeRole.defaultModel)
                            Surface(
                                shape = RoundedCornerShape(14.dp),
                                color = if (isSelected) {
                                    MaterialTheme.colorScheme.primaryContainer.copy(alpha = 0.65f)
                                } else {
                                    MaterialTheme.colorScheme.surfaceContainer
                                },
                                border = if (isSelected) {
                                    BorderStroke(1.dp, MaterialTheme.colorScheme.primary.copy(alpha = 0.45f))
                                } else {
                                    null
                                },
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .clip(RoundedCornerShape(14.dp))
                                    .clickable {
                                        val nextVal = if (modelId == activeRole.defaultModel && activeRole.kind == "chat") null else modelId
                                        onSelectModel(activeRole.role, nextVal)
                                        activeRoleKey = null
                                    },
                            ) {
                                Row(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .padding(horizontal = 14.dp, vertical = 12.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Text(
                                        text = labelFor(modelId),
                                        style = MaterialTheme.typography.bodyMedium,
                                        fontWeight = if (isSelected) FontWeight.SemiBold else FontWeight.Normal,
                                        color = MaterialTheme.colorScheme.onSurface,
                                        maxLines = 2,
                                        overflow = TextOverflow.Ellipsis,
                                        modifier = Modifier.weight(1f),
                                    )
                                    if (isSelected) {
                                        Spacer(modifier = Modifier.width(8.dp))
                                        Icon(
                                            imageVector = Icons.Rounded.Check,
                                            contentDescription = "已选中",
                                            tint = MaterialTheme.colorScheme.primary,
                                            modifier = Modifier.size(18.dp),
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/**
 * 知识库来源溯源底部抽屉：替代网页端右侧多标签面板，点击任意引用芯片即可查看原文片段。
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SourceCitationSheet(
    citation: OrderedCitation,
    onDismiss: () -> Unit,
) {
    val src = citation.source
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        containerColor = MaterialTheme.colorScheme.surfaceContainerLow,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .padding(horizontal = 20.dp)
                .padding(bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Surface(
                    shape = RoundedCornerShape(8.dp),
                    color = MaterialTheme.colorScheme.primaryContainer,
                ) {
                    Text(
                        text = "[${citation.number}]",
                        style = MaterialTheme.typography.labelMedium,
                        fontFamily = FontFamily.Monospace,
                        fontWeight = FontWeight.Bold,
                        color = MaterialTheme.colorScheme.onPrimaryContainer,
                        modifier = Modifier.padding(horizontal = 8.dp, vertical = 3.dp),
                    )
                }
                Icon(
                    imageVector = Icons.AutoMirrored.Rounded.MenuBook,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.primary,
                    modifier = Modifier.size(18.dp),
                )
                Text(
                    text = src.fileName.ifBlank { "知识库片段" },
                    style = MaterialTheme.typography.titleSmall,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
            }

            val metaParts = buildList {
                if (!citation.kbName.isNullOrBlank()) add(citation.kbName)
                if (src.sectionPath.isNotEmpty()) add(src.sectionPath.joinToString(" › "))
            }
            if (metaParts.isNotEmpty()) {
                Text(
                    text = metaParts.joinToString(" · "),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }

            Surface(
                shape = RoundedCornerShape(16.dp),
                color = MaterialTheme.colorScheme.surfaceContainer,
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(max = 340.dp),
            ) {
                Column(
                    modifier = Modifier
                        .verticalScroll(rememberScrollState())
                        .padding(14.dp),
                ) {
                    Text(
                        text = src.content.ifBlank { "（无原文内容）" },
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurface,
                    )
                }
            }
        }
    }
}
