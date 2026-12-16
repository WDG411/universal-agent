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
