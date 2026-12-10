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
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentreact.android.core.network.AnalyticsOverviewResponse
import com.agentreact.android.core.network.DailyMetricPoint
import com.agentreact.android.ui.console.AnalyticsSubTab
import com.agentreact.android.ui.theme.FlDataTable
import com.agentreact.android.ui.theme.FlSectionHeader
import com.agentreact.android.ui.theme.FlTableColumn
import com.agentreact.android.ui.theme.FlTonalCard

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun AnalyticsTab(
    days: Int,
    subTab: AnalyticsSubTab,
    overview: AnalyticsOverviewResponse?,
    loading: Boolean,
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
            OutlinedButton(onClick = onReload) { Text("重新加载") }
        }
    } else if (subTab == AnalyticsSubTab.OVERVIEW) {
        LazyColumn(
            modifier = Modifier.fillMaxSize(),
            contentPadding = PaddingValues(bottom = 28.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            item {
                FlSectionHeader(
                    title = "实时运行状态",
                    subtitle = if (overview.realtime.redisConnected) "Redis 已连接" else "Redis 未连接",
                )
            }
            item {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        MetricCard("5分钟在线", "${overview.realtime.onlineUsers5m}", Modifier.weight(1f))
                        MetricCard("今日活跃", "${overview.realtime.todayDau}", Modifier.weight(1f))
                        MetricCard("活跃会话", "${overview.realtime.activeSessions}", Modifier.weight(1f))
                    }
                    Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        MetricCard("今日对话", "${overview.realtime.todayChatRuns}", Modifier.weight(1f))
                        MetricCard("今日接口请求", "${overview.realtime.todayApiRequests}", Modifier.weight(1f))
                    }
                }
            }
            item {
                FlSectionHeader(
                    title = "累计资源统计",
                    subtitle = if (overview.generatedAt.isNotBlank()) "生成于 ${overview.generatedAt.take(19).replace('T', ' ')}" else null,
                )
            }
            item {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        MetricCard("注册 / 活跃用户", "${overview.totals.totalUsers} / ${overview.totals.activeUsers}", Modifier.weight(1f))
                        MetricCard("会话总数", "${overview.totals.totalThreads}", Modifier.weight(1f))
                    }
                    Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        MetricCard("对话总次数", "${overview.totals.totalRuns}", Modifier.weight(1f))
                        MetricCard("平均响应耗时", "${overview.totals.avgRunDurationMs} ms", Modifier.weight(1f))
                    }
                    Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        MetricCard(
                            "知识库 / 就绪文档",
                            "${overview.totals.totalKnowledgeBases} / ${overview.totals.readyDocuments}",
                            Modifier.weight(1f),
                        )
                        MetricCard(
                            "模型 / 平台",
                            "${overview.totals.totalModels} / ${overview.totals.totalPlatforms}",
                            Modifier.weight(1f),
                        )
                    }
                    Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        MetricCard("启用发信邮箱", "${overview.totals.enabledMailAccounts}", Modifier.weight(1f))
                        MetricCard("已发布公告", "${overview.totals.publishedAnnouncements}", Modifier.weight(1f))
                    }
                }
            }
        }
    } else {
        val dailyColumns = remember {
            listOf<FlTableColumn<DailyMetricPoint>>(
                FlTableColumn("date", "日期", 110.dp, sortKey = { it.date }) { pt ->
                    Text(pt.date, style = MaterialTheme.typography.bodySmall, fontWeight = FontWeight.Medium)
                },
                FlTableColumn("dau", "活跃用户", 86.dp, sortKey = { it.activeUsers }) { pt ->
                    Text("${pt.activeUsers}", style = MaterialTheme.typography.bodySmall)
                },
                FlTableColumn("new_u", "新增用户", 86.dp, sortKey = { it.newUsers }) { pt ->
                    Text("${pt.newUsers}", style = MaterialTheme.typography.bodySmall)
                },
                FlTableColumn("runs", "对话次数", 96.dp, sortKey = { it.chatRuns }) { pt ->
                    Text("${pt.chatRuns} (${pt.chatRunsCompleted}/${pt.chatRunsFailed})", style = MaterialTheme.typography.bodySmall)
                },
                FlTableColumn("docs", "上传文档", 86.dp, sortKey = { it.documentsUploaded }) { pt ->
                    Text("${pt.documentsUploaded}", style = MaterialTheme.typography.bodySmall)
                },
                FlTableColumn("mail", "邮件成功/失败", 104.dp, sortKey = { it.mailSent }) { pt ->
                    Text("${pt.mailSent}/${pt.mailFailed}", style = MaterialTheme.typography.bodySmall)
                },
                FlTableColumn("api", "接口请求", 92.dp, sortKey = { it.apiRequests }) { pt ->
                    Text("${pt.apiRequests}", style = MaterialTheme.typography.bodySmall)
                },
            )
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

@Composable
private fun MetricCard(
    label: String,
    value: String,
    modifier: Modifier = Modifier,
) {
    FlTonalCard(modifier = modifier) {
        Text(
            text = label,
            style = MaterialTheme.typography.labelSmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        Spacer(modifier = Modifier.height(4.dp))
        Text(
            text = value,
            style = MaterialTheme.typography.titleMedium,
            fontWeight = FontWeight.Bold,
            color = MaterialTheme.colorScheme.onSurface,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}
