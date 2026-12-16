package com.agentreact.android.ui.console.tabs

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.Chat
import androidx.compose.material.icons.automirrored.rounded.MenuBook
import androidx.compose.material.icons.rounded.Api
import androidx.compose.material.icons.rounded.BarChart
import androidx.compose.material.icons.rounded.Campaign
import androidx.compose.material.icons.rounded.Email
import androidx.compose.material.icons.rounded.Forum
import androidx.compose.material.icons.rounded.Group
import androidx.compose.material.icons.rounded.Hub
import androidx.compose.material.icons.rounded.Memory
import androidx.compose.material.icons.rounded.Person
import androidx.compose.material.icons.rounded.Speed
import androidx.compose.material.icons.rounded.TrendingUp
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.agentreact.android.core.network.AnalyticsOverviewResponse
import com.agentreact.android.core.network.DailyMetricPoint
import com.agentreact.android.ui.console.AnalyticsSubTab
import com.agentreact.android.ui.theme.FlDataTable
import com.agentreact.android.ui.theme.FlEmptyState
import com.agentreact.android.ui.theme.FlMetricCard
import com.agentreact.android.ui.theme.FlSectionHeader
import com.agentreact.android.ui.theme.FlStatusPill
import com.agentreact.android.ui.theme.FlTableColumn

private data class AnalyticsMetricSpec(
    val label: String,
    val value: String,
    val icon: ImageVector,
    val accentColor: Color,
)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun AnalyticsTab(
    days: Int,
    subTab: AnalyticsSubTab,
    overview: AnalyticsOverviewResponse?,
    loading: Boolean,
    knowledgeEnabled: Boolean = true,
    onSelectDays: (Int) -> Unit,
    onSelectSubTab: (AnalyticsSubTab) -> Unit,
    onReload: () -> Unit,
) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        SingleChoiceSegmentedButtonRow(modifier = Modifier.weight(1f)) {
            listOf(7, 14, 30).forEachIndexed { idx, d ->
                SegmentedButton(
                    selected = days == d,
                    onClick = { onSelectDays(d) },
                    shape = SegmentedButtonDefaults.itemShape(index = idx, count = 3),
                    label = { Text("${d}天", maxLines = 1) },
                )
            }
        }
        SingleChoiceSegmentedButtonRow(modifier = Modifier.weight(1f)) {
            AnalyticsSubTab.entries.forEachIndexed { idx, sub ->
                SegmentedButton(
                    selected = subTab == sub,
                    onClick = { onSelectSubTab(sub) },
                    shape = SegmentedButtonDefaults.itemShape(index = idx, count = 2),
                    label = { Text(sub.label, maxLines = 1) },
                )
            }
        }
    }

    Spacer(modifier = Modifier.height(8.dp))

    if (loading && overview == null) {
        Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
            CircularProgressIndicator()
        }
    } else if (overview == null) {
        Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
            FlEmptyState(
                icon = Icons.Rounded.BarChart,
                title = "暂无统计数据",
                subtitle = "点击下方按钮重新拉取最新运行指标",
                actionLabel = "重新加载",
                onAction = onReload,
            )
        }
    } else if (subTab == AnalyticsSubTab.OVERVIEW) {
        val primary = MaterialTheme.colorScheme.primary
        val secondary = MaterialTheme.colorScheme.secondary
        val tertiary = MaterialTheme.colorScheme.tertiary
        LazyColumn(
            modifier = Modifier.fillMaxSize(),
            contentPadding = PaddingValues(bottom = 28.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            item {
                FlSectionHeader(
                    title = "实时运行状态",
                    icon = Icons.Rounded.TrendingUp,
                    trailing = {
                        FlStatusPill(
                            text = if (overview.realtime.redisConnected) "Redis 在线" else "Redis 离线",
                            dotColor = if (overview.realtime.redisConnected) {
                                Color(0xFF22C55E)
                            } else {
                                MaterialTheme.colorScheme.error
                            },
                        )
                    },
                )
            }
            item {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        FlMetricCard(
                            label = "5分钟在线",
                            value = "${overview.realtime.onlineUsers5m}",
                            icon = Icons.Rounded.Person,
                            accentColor = primary,
                            modifier = Modifier.weight(1f),
                        )
                        FlMetricCard(
                            label = "今日活跃",
                            value = "${overview.realtime.todayDau}",
                            icon = Icons.Rounded.Group,
                            accentColor = secondary,
                            modifier = Modifier.weight(1f),
                        )
                    }
                    Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        FlMetricCard(
                            label = "活跃会话",
                            value = "${overview.realtime.activeSessions}",
                            icon = Icons.Rounded.Hub,
                            accentColor = tertiary,
                            modifier = Modifier.weight(1f),
                        )
                        FlMetricCard(
                            label = "今日对话",
                            value = "${overview.realtime.todayChatRuns}",
                            icon = Icons.AutoMirrored.Rounded.Chat,
                            accentColor = primary,
                            modifier = Modifier.weight(1f),
                        )
                    }
                    FlMetricCard(
                        label = "今日接口请求",
                        value = "${overview.realtime.todayApiRequests}",
                        icon = Icons.Rounded.Api,
                        accentColor = secondary,
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
            }
            item {
                FlSectionHeader(
                    title = "累计资源统计",
                    subtitle = if (overview.generatedAt.isNotBlank()) "生成于 ${overview.generatedAt.take(19).replace('T', ' ')}" else null,
                    icon = Icons.Rounded.BarChart,
                )
            }
            item {
                val totalCards = buildList {
                    add(
                        AnalyticsMetricSpec(
                            label = "注册 / 活跃用户",
                            value = "${overview.totals.totalUsers} / ${overview.totals.activeUsers}",
                            icon = Icons.Rounded.Group,
                            accentColor = primary,
                        ),
                    )
                    add(
                        AnalyticsMetricSpec(
                            label = "会话总数",
                            value = "${overview.totals.totalThreads}",
                            icon = Icons.Rounded.Forum,
                            accentColor = secondary,
                        ),
                    )
                    add(
                        AnalyticsMetricSpec(
                            label = "对话总次数",
                            value = "${overview.totals.totalRuns}",
                            icon = Icons.AutoMirrored.Rounded.Chat,
                            accentColor = primary,
                        ),
                    )
                    add(
                        AnalyticsMetricSpec(
                            label = "平均响应耗时",
                            value = "${overview.totals.avgRunDurationMs} ms",
                            icon = Icons.Rounded.Speed,
                            accentColor = tertiary,
                        ),
                    )
                    if (knowledgeEnabled) {
                        add(
                            AnalyticsMetricSpec(
                                label = "知识库 / 就绪文档",
                                value = "${overview.totals.totalKnowledgeBases} / ${overview.totals.readyDocuments}",
                                icon = Icons.AutoMirrored.Rounded.MenuBook,
                                accentColor = secondary,
                            ),
                        )
                    }
                    add(
                        AnalyticsMetricSpec(
                            label = "模型 / 平台",
                            value = "${overview.totals.totalModels} / ${overview.totals.totalPlatforms}",
                            icon = Icons.Rounded.Memory,
                            accentColor = primary,
                        ),
                    )
                    add(
                        AnalyticsMetricSpec(
                            label = "启用发信邮箱",
                            value = "${overview.totals.enabledMailAccounts}",
                            icon = Icons.Rounded.Email,
                            accentColor = tertiary,
                        ),
                    )
                    add(
                        AnalyticsMetricSpec(
                            label = "已发布公告",
                            value = "${overview.totals.publishedAnnouncements}",
                            icon = Icons.Rounded.Campaign,
                            accentColor = secondary,
                        ),
                    )
                }
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    totalCards.chunked(2).forEach { rowCards ->
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            rowCards.forEach { card ->
                                FlMetricCard(
                                    label = card.label,
                                    value = card.value,
                                    icon = card.icon,
                                    accentColor = card.accentColor,
                                    modifier = Modifier.weight(1f),
                                )
                            }
                        }
                    }
                }
            }
        }
    } else {
        val dailyColumns = remember(knowledgeEnabled) {
            buildList<FlTableColumn<DailyMetricPoint>> {
                add(
                    FlTableColumn("date", "日期", 110.dp, sortKey = { it.date }) { pt ->
                        Text(pt.date, style = MaterialTheme.typography.bodySmall, fontWeight = FontWeight.Medium)
                    },
                )
                add(
                    FlTableColumn("dau", "活跃用户", 86.dp, sortKey = { it.activeUsers }) { pt ->
                        Text("${pt.activeUsers}", style = MaterialTheme.typography.bodySmall)
                    },
                )
                add(
                    FlTableColumn("new_u", "新增用户", 86.dp, sortKey = { it.newUsers }) { pt ->
                        Text("${pt.newUsers}", style = MaterialTheme.typography.bodySmall)
                    },
                )
                add(
                    FlTableColumn("runs", "对话次数", 96.dp, sortKey = { it.chatRuns }) { pt ->
                        Text("${pt.chatRuns} (${pt.chatRunsCompleted}/${pt.chatRunsFailed})", style = MaterialTheme.typography.bodySmall)
                    },
                )
                if (knowledgeEnabled) {
                    add(
                        FlTableColumn("docs", "上传文档", 86.dp, sortKey = { it.documentsUploaded }) { pt ->
                            Text("${pt.documentsUploaded}", style = MaterialTheme.typography.bodySmall)
                        },
                    )
                }
                add(
                    FlTableColumn("mail", "邮件成功/失败", 104.dp, sortKey = { it.mailSent }) { pt ->
                        Text("${pt.mailSent}/${pt.mailFailed}", style = MaterialTheme.typography.bodySmall)
                    },
                )
                add(
                    FlTableColumn("api", "接口请求", 92.dp, sortKey = { it.apiRequests }) { pt ->
                        Text("${pt.apiRequests}", style = MaterialTheme.typography.bodySmall)
                    },
                )
            }
        }
        FlDataTable(
            label = "每日指标",
            data = overview.dailySeries,
            columns = dailyColumns,
            getRowId = { it.date },
            searchText = { it.date },
            defaultPageSize = 20,
            modifier = Modifier.fillMaxSize(),
        )
    }
}
