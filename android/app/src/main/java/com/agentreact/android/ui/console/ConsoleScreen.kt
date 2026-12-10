package com.agentreact.android.ui.console

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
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
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.Delete
import androidx.compose.material.icons.rounded.Edit
import androidx.compose.material.icons.rounded.Logout
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.Send
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentreact.android.core.network.AgentApiClient
import com.agentreact.android.core.network.AnalyticsOverviewResponse
import com.agentreact.android.core.network.AnnouncementItem
import com.agentreact.android.core.network.ConsoleRoleItem
import com.agentreact.android.core.network.ConsoleUserItem
import com.agentreact.android.core.network.CreateAnnouncementRequest
import com.agentreact.android.core.network.DailyMetricPoint
import com.agentreact.android.core.network.MailAccountItem
import com.agentreact.android.core.network.ManagedApiItem
import com.agentreact.android.core.network.SystemPromptItem
import com.agentreact.android.core.network.UpdateAnnouncementRequest
import com.agentreact.android.ui.theme.FlDataTable
import com.agentreact.android.ui.theme.FlSectionHeader
import com.agentreact.android.ui.theme.FlTableColumn
import com.agentreact.android.ui.theme.FlTableFilter
import com.agentreact.android.ui.theme.FlTonalCard
import kotlinx.coroutines.launch

private enum class ConsoleTab(
    val label: String,
    val requiredPermission: String,
) {
    ANALYTICS("数据大屏", "console:analytics:read"),
    USERS("用户管理", "console:users:read"),
    ROLES("角色管理", "console:roles:read"),
    APIS("接口管理", "console:apis:read"),
    PROMPTS("提示词管理", "system:settings:write"),
    MAIL("邮箱管理", "console:mail:read"),
    ANNOUNCEMENTS("公告管理", "console:announcements:read"),
}

private enum class AnalyticsSubTab(val label: String) {
    OVERVIEW("指标总览"),
    DAILY("每日明细"),
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ConsoleScreen(
    apiClient: AgentApiClient,
    permissions: Set<String>,
    currentUserId: Int?,
    onBack: () -> Unit,
) {
    val scope = rememberCoroutineScope()
    val visibleTabs = remember(permissions) {
        ConsoleTab.entries.filter { it.requiredPermission in permissions }
    }
    var activeTab by remember(visibleTabs) {
        mutableStateOf(visibleTabs.firstOrNull())
    }

    var loading by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var feedback by remember { mutableStateOf<String?>(null) }
    var errorMsg by remember { mutableStateOf<String?>(null) }

    // 7 modules state
    var analyticsDays by remember { mutableIntStateOf(7) }
    var analyticsSubTab by remember { mutableStateOf(AnalyticsSubTab.OVERVIEW) }
    var analytics by remember { mutableStateOf<AnalyticsOverviewResponse?>(null) }
    var users by remember { mutableStateOf<List<ConsoleUserItem>>(emptyList()) }
    var roles by remember { mutableStateOf<List<ConsoleRoleItem>>(emptyList()) }
    var apis by remember { mutableStateOf<List<ManagedApiItem>>(emptyList()) }
    var prompts by remember { mutableStateOf<List<SystemPromptItem>>(emptyList()) }
    val promptDrafts = remember { mutableStateMapOf<String, String>() }
    var mailAccounts by remember { mutableStateOf<List<MailAccountItem>>(emptyList()) }
    var announcements by remember { mutableStateOf<List<AnnouncementItem>>(emptyList()) }

    // Dialog states
    var deletingUser by remember { mutableStateOf<ConsoleUserItem?>(null) }
    var deletingRole by remember { mutableStateOf<ConsoleRoleItem?>(null) }
    var testingMail by remember { mutableStateOf<MailAccountItem?>(null) }
    var testMailRecipient by remember { mutableStateOf("") }
    var deletingMail by remember { mutableStateOf<MailAccountItem?>(null) }
    var creatingAnnouncement by remember { mutableStateOf(false) }
    var editingAnnouncement by remember { mutableStateOf<AnnouncementItem?>(null) }
    var deletingAnnouncement by remember { mutableStateOf<AnnouncementItem?>(null) }

    fun loadTab(tab: ConsoleTab, forceRefresh: Boolean = false) {
        scope.launch {
            loading = true
            errorMsg = null
            runCatching {
                when (tab) {
                    ConsoleTab.ANALYTICS -> {
                        analytics = apiClient.fetchConsoleAnalytics(days = analyticsDays, forceRefresh = forceRefresh)
                    }
                    ConsoleTab.USERS -> {
                        users = apiClient.fetchConsoleUsers()
                    }
                    ConsoleTab.ROLES -> {
                        roles = apiClient.fetchConsoleRoles()
                    }
                    ConsoleTab.APIS -> {
                        apis = apiClient.fetchConsoleApis()
                    }
                    ConsoleTab.PROMPTS -> {
                        val list = apiClient.fetchConsolePrompts()
                        prompts = list
                        list.forEach { item ->
                            promptDrafts[item.key] = item.content
                        }
                    }
                    ConsoleTab.MAIL -> {
                        mailAccounts = apiClient.fetchConsoleMailAccounts()
                    }
                    ConsoleTab.ANNOUNCEMENTS -> {
                        announcements = apiClient.fetchConsoleAnnouncements()
                    }
                }
            }.onFailure { err ->
                errorMsg = err.message ?: "加载控制台数据失败"
            }
            loading = false
        }
    }

    LaunchedEffect(activeTab, analyticsDays) {
        val tab = activeTab ?: return@LaunchedEffect
        loadTab(tab, forceRefresh = false)
    }

    Scaffold(
        containerColor = MaterialTheme.colorScheme.background,
        topBar = {
            TopAppBar(
                colors = TopAppBarDefaults.topAppBarColors(
                    containerColor = MaterialTheme.colorScheme.background,
                ),
                navigationIcon = {
                    IconButton(onClick = onBack) {
                        Icon(Icons.AutoMirrored.Rounded.ArrowBack, contentDescription = "返回工作台")
                    }
                },
                title = {
                    Text(
                        text = "系统控制台",
                        style = MaterialTheme.typography.titleMedium,
                        fontWeight = FontWeight.SemiBold,
                    )
                },
                actions = {
                    if (activeTab != null) {
                        IconButton(
                            onClick = { activeTab?.let { loadTab(it, forceRefresh = true) } },
                            enabled = !loading && !busy,
                        ) {
                            Icon(Icons.Rounded.Refresh, contentDescription = "刷新")
                        }
                    }
                },
            )
        },
    ) { innerPadding ->
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(innerPadding),
        ) {
            if (visibleTabs.isEmpty() || activeTab == null) {
                Box(
                    modifier = Modifier
                        .fillMaxSize()
                        .padding(24.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    FlTonalCard(modifier = Modifier.fillMaxWidth()) {
                        Text(
                            text = "暂无可用的控制台模块权限",
                            style = MaterialTheme.typography.titleSmall,
                            fontWeight = FontWeight.SemiBold,
                        )
                        Spacer(modifier = Modifier.height(6.dp))
                        Text(
                            text = "当前账号未分配控制台管理权限，请联系管理员配置对应角色",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                        Spacer(modifier = Modifier.height(12.dp))
                        OutlinedButton(onClick = onBack) {
                            Text("返回工作台")
                        }
                    }
                }
                return@Column
            }

            // 顶部横向可滚动模块导航栏
            LazyRow(
                modifier = Modifier.fillMaxWidth(),
                contentPadding = PaddingValues(horizontal = 16.dp, vertical = 6.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                items(visibleTabs, key = { it.name }) { tab ->
                    val selected = tab == activeTab
                    Surface(
                        shape = RoundedCornerShape(999.dp),
                        color = if (selected) {
                            MaterialTheme.colorScheme.primaryContainer
                        } else {
                            MaterialTheme.colorScheme.surfaceContainerHigh
                        },
                        modifier = Modifier
                            .clip(RoundedCornerShape(999.dp))
                            .clickable {
                                feedback = null
                                errorMsg = null
                                activeTab = tab
                            },
                    ) {
                        Text(
                            text = tab.label,
                            style = MaterialTheme.typography.labelMedium,
                            fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium,
                            color = if (selected) {
                                MaterialTheme.colorScheme.onPrimaryContainer
                            } else {
                                MaterialTheme.colorScheme.onSurfaceVariant
                            },
                            maxLines = 1,
                            modifier = Modifier.padding(horizontal = 14.dp, vertical = 8.dp),
                        )
                    }
                }
            }

            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.4f))

            Column(
                modifier = Modifier
                    .fillMaxSize()
                    .padding(horizontal = 16.dp),
            ) {
                feedback?.let { msg ->
                    Surface(
                        shape = RoundedCornerShape(14.dp),
                        color = MaterialTheme.colorScheme.primaryContainer.copy(alpha = 0.7f),
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(top = 8.dp),
                    ) {
                        Row(
                            modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                text = msg,
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onPrimaryContainer,
                                modifier = Modifier.weight(1f),
                            )
                            TextButton(onClick = { feedback = null }) { Text("关闭") }
                        }
                    }
                }

                errorMsg?.let { err ->
                    Surface(
                        shape = RoundedCornerShape(14.dp),
                        color = MaterialTheme.colorScheme.errorContainer.copy(alpha = 0.8f),
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(top = 8.dp),
                    ) {
                        Row(
                            modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                text = err,
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onErrorContainer,
                                modifier = Modifier.weight(1f),
                            )
                            TextButton(onClick = { errorMsg = null }) { Text("关闭") }
                        }
                    }
                }

                Spacer(modifier = Modifier.height(8.dp))

                val currentTab = activeTab!!
                when (currentTab) {
                    ConsoleTab.ANALYTICS -> {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            SingleChoiceSegmentedButtonRow(modifier = Modifier.weight(1f)) {
                                listOf(7, 14, 30).forEachIndexed { idx, d ->
                                    SegmentedButton(
                                        selected = analyticsDays == d,
                                        onClick = { analyticsDays = d },
                                        shape = SegmentedButtonDefaults.itemShape(index = idx, count = 3),
                                        label = { Text("${d}天", maxLines = 1) },
                                    )
                                }
                            }
                            SingleChoiceSegmentedButtonRow(modifier = Modifier.weight(1f)) {
                                AnalyticsSubTab.entries.forEachIndexed { idx, sub ->
                                    SegmentedButton(
                                        selected = analyticsSubTab == sub,
                                        onClick = { analyticsSubTab = sub },
                                        shape = SegmentedButtonDefaults.itemShape(index = idx, count = 2),
                                        label = { Text(sub.label, maxLines = 1) },
                                    )
                                }
                            }
                        }

                        Spacer(modifier = Modifier.height(8.dp))

                        val overview = analytics
                        if (loading && overview == null) {
                            Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                                CircularProgressIndicator()
                            }
                        } else if (overview == null) {
                            Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                                OutlinedButton(onClick = { loadTab(ConsoleTab.ANALYTICS, forceRefresh = true) }) {
                                    Text("重新加载")
                                }
                            }
                        } else if (analyticsSubTab == AnalyticsSubTab.OVERVIEW) {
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
                                        Row(
                                            modifier = Modifier.fillMaxWidth(),
                                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                                        ) {
                                            MetricCard("5分钟在线", "${overview.realtime.onlineUsers5m}", Modifier.weight(1f))
                                            MetricCard("今日活跃", "${overview.realtime.todayDau}", Modifier.weight(1f))
                                            MetricCard("活跃会话", "${overview.realtime.activeSessions}", Modifier.weight(1f))
                                        }
                                        Row(
                                            modifier = Modifier.fillMaxWidth(),
                                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                                        ) {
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
                                        Row(
                                            modifier = Modifier.fillMaxWidth(),
                                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                                        ) {
                                            MetricCard(
                                                "注册 / 活跃用户",
                                                "${overview.totals.totalUsers} / ${overview.totals.activeUsers}",
                                                Modifier.weight(1f),
                                            )
                                            MetricCard("会话总数", "${overview.totals.totalThreads}", Modifier.weight(1f))
                                        }
                                        Row(
                                            modifier = Modifier.fillMaxWidth(),
                                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                                        ) {
                                            MetricCard("对话总次数", "${overview.totals.totalRuns}", Modifier.weight(1f))
                                            MetricCard("平均响应耗时", "${overview.totals.avgRunDurationMs} ms", Modifier.weight(1f))
                                        }
                                        Row(
                                            modifier = Modifier.fillMaxWidth(),
                                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                                        ) {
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
                                        Row(
                                            modifier = Modifier.fillMaxWidth(),
                                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                                        ) {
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

                    ConsoleTab.USERS -> {
                        val canWrite = "console:users:write" in permissions
                        if (loading && users.isEmpty()) {
                            Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                                CircularProgressIndicator()
                            }
                        } else {
                            val statusFilters = remember {
                                listOf(
                                    FlTableFilter<ConsoleUserItem>(
                                        id = "status",
                                        label = "状态",
                                        options = listOf("active" to "正常", "disabled" to "已禁用"),
                                        valueOf = { it.status },
                                    ),
                                )
                            }
                            val userColumns = remember(canWrite, busy, currentUserId) {
                                buildList<FlTableColumn<ConsoleUserItem>> {
                                    add(
                                        FlTableColumn("user", "用户", 168.dp, sortKey = { it.username.lowercase() }) { u ->
                                            Column {
                                                Text(
                                                    text = if (u.id == currentUserId) "${u.username}（当前）" else u.username,
                                                    style = MaterialTheme.typography.bodyMedium,
                                                    fontWeight = FontWeight.SemiBold,
                                                    maxLines = 1,
                                                    overflow = TextOverflow.Ellipsis,
                                                )
                                                if (u.email.isNotBlank()) {
                                                    Text(
                                                        text = u.email,
                                                        style = MaterialTheme.typography.labelSmall,
                                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                                        maxLines = 1,
                                                        overflow = TextOverflow.Ellipsis,
                                                    )
                                                }
                                            }
                                        },
                                    )
                                    add(
                                        FlTableColumn("roles", "角色", 120.dp) { u ->
                                            Text(
                                                text = u.roles.joinToString(", ").ifBlank { "-" },
                                                style = MaterialTheme.typography.bodySmall,
                                                maxLines = 2,
                                                overflow = TextOverflow.Ellipsis,
                                            )
                                        },
                                    )
                                    add(
                                        FlTableColumn("sessions", "会话数", 76.dp, sortKey = { it.activeSessions }) { u ->
                                            Text("${u.activeSessions}", style = MaterialTheme.typography.bodySmall)
                                        },
                                    )
                                    add(
                                        FlTableColumn("status", "状态", 92.dp, sortKey = { it.status }) { u ->
                                            val active = u.status == "active"
                                            if (canWrite && u.id != currentUserId) {
                                                Switch(
                                                    checked = active,
                                                    enabled = !busy,
                                                    onCheckedChange = { checked ->
                                                        scope.launch {
                                                            busy = true
                                                            errorMsg = null
                                                            runCatching {
                                                                apiClient.setConsoleUserStatus(
                                                                    userId = u.id,
                                                                    status = if (checked) "active" else "disabled",
                                                                )
                                                            }.onSuccess { updated ->
                                                                users = users.map { if (it.id == updated.id) updated else it }
                                                                feedback = "已${if (checked) "启用" else "禁用"}用户 ${u.username}"
                                                            }.onFailure { err ->
                                                                errorMsg = err.message ?: "更新用户状态失败"
                                                            }
                                                            busy = false
                                                        }
                                                    },
                                                )
                                            } else {
                                                StatusPill(
                                                    label = if (active) "正常" else "已禁用",
                                                    active = active,
                                                )
                                            }
                                        },
                                    )
                                    if (canWrite) {
                                        add(
                                            FlTableColumn("actions", "操作", 104.dp) { u ->
                                                Row(verticalAlignment = Alignment.CenterVertically) {
                                                    IconButton(
                                                        enabled = !busy && u.activeSessions > 0,
                                                        onClick = {
                                                            scope.launch {
                                                                busy = true
                                                                errorMsg = null
                                                                runCatching { apiClient.revokeConsoleUserSessions(u.id) }
                                                                    .onSuccess { resp ->
                                                                        feedback = "已强制下线 ${u.username}（注销 ${resp.revokedSessions} 个会话）"
                                                                        loadTab(ConsoleTab.USERS)
                                                                    }
                                                                    .onFailure { err ->
                                                                        errorMsg = err.message ?: "注销会话失败"
                                                                    }
                                                                busy = false
                                                            }
                                                        },
                                                    ) {
                                                        Icon(
                                                            Icons.Rounded.Logout,
                                                            contentDescription = "强制下线",
                                                            modifier = Modifier.size(18.dp),
                                                        )
                                                    }
                                                    IconButton(
                                                        enabled = !busy && u.id != currentUserId,
                                                        onClick = { deletingUser = u },
                                                    ) {
                                                        Icon(
                                                            Icons.Rounded.Delete,
                                                            contentDescription = "删除用户",
                                                            tint = if (u.id != currentUserId) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.outline,
                                                            modifier = Modifier.size(18.dp),
                                                        )
                                                    }
                                                }
                                            },
                                        )
                                    }
                                }
                            }
                            FlDataTable(
                                label = "用户",
                                data = users,
                                columns = userColumns,
                                filters = statusFilters,
                                getRowId = { it.id.toString() },
                                searchText = { "${it.username} ${it.email} ${it.roles.joinToString(" ")}" },
                                modifier = Modifier.fillMaxSize(),
                            )
                        }
                    }

                    ConsoleTab.ROLES -> {
                        val canWrite = "console:roles:write" in permissions
                        if (loading && roles.isEmpty()) {
                            Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                                CircularProgressIndicator()
                            }
                        } else {
                            val roleFilters = remember {
                                listOf(
                                    FlTableFilter<ConsoleRoleItem>(
                                        id = "type",
                                        label = "类型",
                                        options = listOf("system" to "系统内置", "custom" to "自定义"),
                                        valueOf = { if (it.isSystem) "system" else "custom" },
                                    ),
                                )
                            }
                            val roleColumns = remember(canWrite, busy) {
                                buildList<FlTableColumn<ConsoleRoleItem>> {
                                    add(
                                        FlTableColumn("name", "角色", 156.dp, sortKey = { it.name.lowercase() }) { r ->
                                            Column {
                                                Text(
                                                    text = r.name,
                                                    style = MaterialTheme.typography.bodyMedium,
                                                    fontWeight = FontWeight.SemiBold,
                                                    maxLines = 1,
                                                    overflow = TextOverflow.Ellipsis,
                                                )
                                                Text(
                                                    text = r.code,
                                                    style = MaterialTheme.typography.labelSmall,
                                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                                )
                                            }
                                        },
                                    )
                                    add(
                                        FlTableColumn("type", "类型", 88.dp) { r ->
                                            StatusPill(
                                                label = if (r.isSystem) "系统内置" else "自定义",
                                                active = r.isSystem,
                                            )
                                        },
                                    )
                                    add(
                                        FlTableColumn("perms", "权限数", 78.dp, sortKey = { it.permissions.size }) { r ->
                                            Text("${r.permissions.size}", style = MaterialTheme.typography.bodySmall)
                                        },
                                    )
                                    add(
                                        FlTableColumn("users", "用户数", 78.dp, sortKey = { it.userCount }) { r ->
                                            Text("${r.userCount}", style = MaterialTheme.typography.bodySmall)
                                        },
                                    )
                                    add(
                                        FlTableColumn("desc", "描述", 160.dp) { r ->
                                            Text(
                                                text = r.description.ifBlank { "-" },
                                                style = MaterialTheme.typography.bodySmall,
                                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                                maxLines = 2,
                                                overflow = TextOverflow.Ellipsis,
                                            )
                                        },
                                    )
                                    if (canWrite) {
                                        add(
                                            FlTableColumn("actions", "操作", 68.dp) { r ->
                                                IconButton(
                                                    enabled = !busy && !r.isSystem,
                                                    onClick = { deletingRole = r },
                                                ) {
                                                    Icon(
                                                        Icons.Rounded.Delete,
                                                        contentDescription = "删除角色",
                                                        tint = if (!r.isSystem) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.outline,
                                                        modifier = Modifier.size(18.dp),
                                                    )
                                                }
                                            },
                                        )
                                    }
                                }
                            }
                            FlDataTable(
                                label = "角色",
                                data = roles,
                                columns = roleColumns,
                                filters = roleFilters,
                                getRowId = { it.code },
                                searchText = { "${it.name} ${it.code} ${it.description}" },
                                modifier = Modifier.fillMaxSize(),
                            )
                        }
                    }

                    ConsoleTab.APIS -> {
                        val canWrite = "console:apis:write" in permissions
                        if (loading && apis.isEmpty()) {
                            Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                                CircularProgressIndicator()
                            }
                        } else {
                            val methodOptions = remember(apis) {
                                apis.map { it.method.uppercase() }.distinct().sorted().map { it to it }
                            }
                            val apiFilters = remember(methodOptions) {
                                buildList {
                                    if (methodOptions.isNotEmpty()) {
                                        add(FlTableFilter<ManagedApiItem>("method", "方法", methodOptions) { it.method.uppercase() })
                                    }
                                    add(
                                        FlTableFilter<ManagedApiItem>(
                                            id = "status",
                                            label = "状态",
                                            options = listOf("enabled" to "已启用", "disabled" to "已停用"),
                                            valueOf = { if (it.enabled) "enabled" else "disabled" },
                                        ),
                                    )
                                }
                            }
                            val apiColumns = remember(canWrite, busy) {
                                listOf<FlTableColumn<ManagedApiItem>>(
                                    FlTableColumn("path", "接口路径", 200.dp, sortKey = { it.path }) { api ->
                                        Column {
                                            Row(
                                                verticalAlignment = Alignment.CenterVertically,
                                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                                            ) {
                                                Surface(
                                                    shape = RoundedCornerShape(6.dp),
                                                    color = MaterialTheme.colorScheme.secondaryContainer,
                                                ) {
                                                    Text(
                                                        text = api.method.uppercase(),
                                                        style = MaterialTheme.typography.labelSmall,
                                                        fontWeight = FontWeight.SemiBold,
                                                        color = MaterialTheme.colorScheme.onSecondaryContainer,
                                                        modifier = Modifier.padding(horizontal = 5.dp, vertical = 1.dp),
                                                    )
                                                }
                                                Text(
                                                    text = api.path,
                                                    style = MaterialTheme.typography.bodySmall,
                                                    fontWeight = FontWeight.Medium,
                                                    maxLines = 1,
                                                    overflow = TextOverflow.Ellipsis,
                                                )
                                            }
                                            if (api.name.isNotBlank()) {
                                                Text(
                                                    text = api.name,
                                                    style = MaterialTheme.typography.labelSmall,
                                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                                    maxLines = 1,
                                                    overflow = TextOverflow.Ellipsis,
                                                )
                                            }
                                        }
                                    },
                                    FlTableColumn("desc", "说明", 160.dp) { api ->
                                        Text(
                                            text = api.description.ifBlank { "-" },
                                            style = MaterialTheme.typography.bodySmall,
                                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                                            maxLines = 2,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                    },
                                    FlTableColumn("enabled", "启用", 84.dp, sortKey = { it.enabled }) { api ->
                                        if (canWrite) {
                                            Switch(
                                                checked = api.enabled,
                                                enabled = !busy,
                                                onCheckedChange = { checked ->
                                                    scope.launch {
                                                        busy = true
                                                        errorMsg = null
                                                        runCatching { apiClient.toggleConsoleApi(api.key, checked) }
                                                            .onSuccess { updated ->
                                                                apis = apis.map { if (it.key == updated.key) updated else it }
                                                                feedback = "已${if (checked) "启用" else "停用"}接口 ${api.path}"
                                                            }
                                                            .onFailure { err ->
                                                                errorMsg = err.message ?: "切换接口状态失败"
                                                            }
                                                        busy = false
                                                    }
                                                },
                                            )
                                        } else {
                                            StatusPill(
                                                label = if (api.enabled) "已启用" else "已停用",
                                                active = api.enabled,
                                            )
                                        }
                                    },
                                )
                            }
                            FlDataTable(
                                label = "接口",
                                data = apis,
                                columns = apiColumns,
                                filters = apiFilters,
                                getRowId = { it.key },
                                searchText = { "${it.method} ${it.path} ${it.name} ${it.description}" },
                                modifier = Modifier.fillMaxSize(),
                            )
                        }
                    }

                    ConsoleTab.PROMPTS -> {
                        if (loading && prompts.isEmpty()) {
                            Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                                CircularProgressIndicator()
                            }
                        } else if (prompts.isEmpty()) {
                            Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                                Text("暂无系统提示词", color = MaterialTheme.colorScheme.onSurfaceVariant)
                            }
                        } else {
                            LazyColumn(
                                modifier = Modifier.fillMaxSize(),
                                contentPadding = PaddingValues(bottom = 28.dp),
                                verticalArrangement = Arrangement.spacedBy(12.dp),
                            ) {
                                items(prompts, key = { it.key }) { item ->
                                    val draft = promptDrafts[item.key] ?: item.content
                                    val dirty = draft != item.content
                                    FlTonalCard(modifier = Modifier.fillMaxWidth()) {
                                        Row(
                                            modifier = Modifier.fillMaxWidth(),
                                            verticalAlignment = Alignment.CenterVertically,
                                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                                        ) {
                                            Text(
                                                text = item.name,
                                                style = MaterialTheme.typography.titleSmall,
                                                fontWeight = FontWeight.SemiBold,
                                                modifier = Modifier.weight(1f),
                                            )
                                            StatusPill(
                                                label = if (item.isCustomized) "已自定义" else "默认",
                                                active = item.isCustomized,
                                            )
                                        }
                                        if (item.description.isNotBlank()) {
                                            Spacer(modifier = Modifier.height(4.dp))
                                            Text(
                                                text = item.description,
                                                style = MaterialTheme.typography.bodySmall,
                                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                            )
                                        }
                                        Spacer(modifier = Modifier.height(8.dp))
                                        OutlinedTextField(
                                            value = draft,
                                            onValueChange = { promptDrafts[item.key] = it },
                                            minLines = 3,
                                            maxLines = 8,
                                            shape = RoundedCornerShape(14.dp),
                                            modifier = Modifier.fillMaxWidth(),
                                        )
                                        Spacer(modifier = Modifier.height(8.dp))
                                        Row(
                                            modifier = Modifier.fillMaxWidth(),
                                            horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End),
                                        ) {
                                            OutlinedButton(
                                                enabled = !busy && item.isCustomized,
                                                onClick = {
                                                    scope.launch {
                                                        busy = true
                                                        errorMsg = null
                                                        runCatching { apiClient.resetConsolePrompt(item.key) }
                                                            .onSuccess { updated ->
                                                                prompts = prompts.map { if (it.key == updated.key) updated else it }
                                                                promptDrafts[updated.key] = updated.content
                                                                feedback = "已恢复「${item.name}」为默认值"
                                                            }
                                                            .onFailure { err ->
                                                                errorMsg = err.message ?: "重置提示词失败"
                                                            }
                                                        busy = false
                                                    }
                                                },
                                            ) {
                                                Text("恢复默认")
                                            }
                                            Button(
                                                enabled = !busy && dirty && (item.allowEmpty || draft.isNotBlank()),
                                                onClick = {
                                                    scope.launch {
                                                        busy = true
                                                        errorMsg = null
                                                        runCatching { apiClient.updateConsolePrompt(item.key, draft) }
                                                            .onSuccess { updated ->
                                                                prompts = prompts.map { if (it.key == updated.key) updated else it }
                                                                promptDrafts[updated.key] = updated.content
                                                                feedback = "已保存「${item.name}」"
                                                            }
                                                            .onFailure { err ->
                                                                errorMsg = err.message ?: "保存提示词失败"
                                                            }
                                                        busy = false
                                                    }
                                                },
                                            ) {
                                                Text("保存")
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    ConsoleTab.MAIL -> {
                        val canWrite = "console:mail:write" in permissions
                        if (loading && mailAccounts.isEmpty()) {
                            Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                                CircularProgressIndicator()
                            }
                        } else {
                            val mailFilters = remember {
                                listOf(
                                    FlTableFilter<MailAccountItem>(
                                        id = "status",
                                        label = "状态",
                                        options = listOf("enabled" to "已启用", "disabled" to "已停用"),
                                        valueOf = { if (it.enabled) "enabled" else "disabled" },
                                    ),
                                )
                            }
                            val mailColumns = remember(canWrite, busy) {
                                buildList<FlTableColumn<MailAccountItem>> {
                                    add(
                                        FlTableColumn("name", "发信账号", 170.dp, sortKey = { it.name.lowercase() }) { m ->
                                            Column {
                                                Text(
                                                    text = m.name,
                                                    style = MaterialTheme.typography.bodyMedium,
                                                    fontWeight = FontWeight.SemiBold,
                                                    maxLines = 1,
                                                    overflow = TextOverflow.Ellipsis,
                                                )
                                                Text(
                                                    text = m.fromEmail.ifBlank { m.username },
                                                    style = MaterialTheme.typography.labelSmall,
                                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                                    maxLines = 1,
                                                    overflow = TextOverflow.Ellipsis,
                                                )
                                            }
                                        },
                                    )
                                    add(
                                        FlTableColumn("smtp", "SMTP", 160.dp) { m ->
                                            Text(
                                                text = "${m.smtpHost}:${m.smtpPort}",
                                                style = MaterialTheme.typography.bodySmall,
                                                maxLines = 1,
                                                overflow = TextOverflow.Ellipsis,
                                            )
                                        },
                                    )
                                    add(
                                        FlTableColumn("priority", "优先级", 72.dp, sortKey = { it.priority }) { m ->
                                            Text("${m.priority}", style = MaterialTheme.typography.bodySmall)
                                        },
                                    )
                                    add(
                                        FlTableColumn("enabled", "启用", 84.dp, sortKey = { it.enabled }) { m ->
                                            if (canWrite) {
                                                Switch(
                                                    checked = m.enabled,
                                                    enabled = !busy,
                                                    onCheckedChange = { checked ->
                                                        scope.launch {
                                                            busy = true
                                                            errorMsg = null
                                                            runCatching { apiClient.toggleConsoleMailAccount(m.id, checked) }
                                                                .onSuccess { updated ->
                                                                    mailAccounts = mailAccounts.map { if (it.id == updated.id) updated else it }
                                                                    feedback = "已${if (checked) "启用" else "停用"}发信账号 ${m.name}"
                                                                }
                                                                .onFailure { err ->
                                                                    errorMsg = err.message ?: "切换邮箱状态失败"
                                                                }
                                                            busy = false
                                                        }
                                                    },
                                                )
                                            } else {
                                                StatusPill(
                                                    label = if (m.enabled) "已启用" else "已停用",
                                                    active = m.enabled,
                                                )
                                            }
                                        },
                                    )
                                    if (canWrite) {
                                        add(
                                            FlTableColumn("actions", "操作", 104.dp) { m ->
                                                Row(verticalAlignment = Alignment.CenterVertically) {
                                                    IconButton(
                                                        enabled = !busy,
                                                        onClick = {
                                                            testMailRecipient = m.fromEmail
                                                            testingMail = m
                                                        },
                                                    ) {
                                                        Icon(
                                                            Icons.Rounded.Send,
                                                            contentDescription = "发送测试邮件",
                                                            modifier = Modifier.size(18.dp),
                                                        )
                                                    }
                                                    IconButton(
                                                        enabled = !busy,
                                                        onClick = { deletingMail = m },
                                                    ) {
                                                        Icon(
                                                            Icons.Rounded.Delete,
                                                            contentDescription = "删除邮箱",
                                                            tint = MaterialTheme.colorScheme.error,
                                                            modifier = Modifier.size(18.dp),
                                                        )
                                                    }
                                                }
                                            },
                                        )
                                    }
                                }
                            }
                            FlDataTable(
                                label = "邮箱账号",
                                data = mailAccounts,
                                columns = mailColumns,
                                filters = mailFilters,
                                getRowId = { it.id },
                                searchText = { "${it.name} ${it.fromEmail} ${it.smtpHost}" },
                                modifier = Modifier.fillMaxSize(),
                            )
                        }
                    }

                    ConsoleTab.ANNOUNCEMENTS -> {
                        val canWrite = "console:announcements:write" in permissions
                        if (loading && announcements.isEmpty()) {
                            Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                                CircularProgressIndicator()
                            }
                        } else {
                            val annFilters = remember {
                                listOf(
                                    FlTableFilter<AnnouncementItem>(
                                        id = "published",
                                        label = "状态",
                                        options = listOf("published" to "已发布", "draft" to "未发布"),
                                        valueOf = { if (it.published) "published" else "draft" },
                                    ),
                                    FlTableFilter<AnnouncementItem>(
                                        id = "level",
                                        label = "级别",
                                        options = listOf("info" to "通知", "warning" to "提醒", "critical" to "紧急"),
                                        valueOf = { it.level },
                                    ),
                                )
                            }
                            val annColumns = remember(canWrite, busy) {
                                buildList<FlTableColumn<AnnouncementItem>> {
                                    add(
                                        FlTableColumn("title", "标题与内容", 200.dp, sortKey = { it.title.lowercase() }) { a ->
                                            Column {
                                                Text(
                                                    text = a.title,
                                                    style = MaterialTheme.typography.bodyMedium,
                                                    fontWeight = FontWeight.SemiBold,
                                                    maxLines = 1,
                                                    overflow = TextOverflow.Ellipsis,
                                                )
                                                Text(
                                                    text = a.content,
                                                    style = MaterialTheme.typography.labelSmall,
                                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                                    maxLines = 2,
                                                    overflow = TextOverflow.Ellipsis,
                                                )
                                            }
                                        },
                                    )
                                    add(
                                        FlTableColumn("level", "级别", 78.dp, sortKey = { it.level }) { a ->
                                            val label = when (a.level) {
                                                "warning" -> "提醒"
                                                "critical" -> "紧急"
                                                else -> "通知"
                                            }
                                            StatusPill(label = label, active = a.level != "info")
                                        },
                                    )
                                    add(
                                        FlTableColumn("published", "发布", 84.dp, sortKey = { it.published }) { a ->
                                            if (canWrite) {
                                                Switch(
                                                    checked = a.published,
                                                    enabled = !busy,
                                                    onCheckedChange = { checked ->
                                                        scope.launch {
                                                            busy = true
                                                            errorMsg = null
                                                            runCatching { apiClient.toggleConsoleAnnouncement(a.id, checked) }
                                                                .onSuccess { updated ->
                                                                    announcements = announcements.map { if (it.id == updated.id) updated else it }
                                                                    feedback = "已${if (checked) "发布" else "下线"}公告「${a.title}」"
                                                                }
                                                                .onFailure { err ->
                                                                    errorMsg = err.message ?: "切换公告状态失败"
                                                                }
                                                            busy = false
                                                        }
                                                    },
                                                )
                                            } else {
                                                StatusPill(
                                                    label = if (a.published) "已发布" else "未发布",
                                                    active = a.published,
                                                )
                                            }
                                        },
                                    )
                                    if (canWrite) {
                                        add(
                                            FlTableColumn("actions", "操作", 104.dp) { a ->
                                                Row(verticalAlignment = Alignment.CenterVertically) {
                                                    IconButton(
                                                        enabled = !busy,
                                                        onClick = { editingAnnouncement = a },
                                                    ) {
                                                        Icon(
                                                            Icons.Rounded.Edit,
                                                            contentDescription = "编辑公告",
                                                            modifier = Modifier.size(18.dp),
                                                        )
                                                    }
                                                    IconButton(
                                                        enabled = !busy,
                                                        onClick = { deletingAnnouncement = a },
                                                    ) {
                                                        Icon(
                                                            Icons.Rounded.Delete,
                                                            contentDescription = "删除公告",
                                                            tint = MaterialTheme.colorScheme.error,
                                                            modifier = Modifier.size(18.dp),
                                                        )
                                                    }
                                                }
                                            },
                                        )
                                    }
                                }
                            }
                            FlDataTable(
                                label = "公告",
                                data = announcements,
                                columns = annColumns,
                                filters = annFilters,
                                getRowId = { it.id },
                                searchText = { "${it.title} ${it.content}" },
                                action = if (canWrite) {
                                    {
                                        FilledTonalButton(
                                            enabled = !busy,
                                            onClick = { creatingAnnouncement = true },
                                        ) {
                                            Icon(Icons.Rounded.Add, contentDescription = null, modifier = Modifier.size(16.dp))
                                            Spacer(modifier = Modifier.width(4.dp))
                                            Text("新建公告")
                                        }
                                    }
                                } else null,
                                modifier = Modifier.fillMaxSize(),
                            )
                        }
                    }
                }
            }
        }
    }

    // 删除用户确认
    deletingUser?.let { target ->
        AlertDialog(
            onDismissRequest = { deletingUser = null },
            title = { Text("删除用户") },
            text = { Text("确认删除用户「${target.username}」？此操作不可撤销") },
            confirmButton = {
                TextButton(
                    onClick = {
                        deletingUser = null
                        scope.launch {
                            busy = true
                            errorMsg = null
                            runCatching { apiClient.deleteConsoleUser(target.id) }
                                .onSuccess {
                                    users = users.filterNot { it.id == target.id }
                                    feedback = "已删除用户 ${target.username}"
                                }
                                .onFailure { err -> errorMsg = err.message ?: "删除用户失败" }
                            busy = false
                        }
                    },
                ) { Text("删除", color = MaterialTheme.colorScheme.error) }
            },
            dismissButton = {
                TextButton(onClick = { deletingUser = null }) { Text("取消") }
            },
        )
    }

    // 删除角色确认
    deletingRole?.let { target ->
        AlertDialog(
            onDismissRequest = { deletingRole = null },
            title = { Text("删除角色") },
            text = { Text("确认删除角色「${target.name}」(${target.code})？") },
            confirmButton = {
                TextButton(
                    onClick = {
                        deletingRole = null
                        scope.launch {
                            busy = true
                            errorMsg = null
                            runCatching { apiClient.deleteConsoleRole(target.code) }
                                .onSuccess {
                                    roles = roles.filterNot { it.code == target.code }
                                    feedback = "已删除角色 ${target.name}"
                                }
                                .onFailure { err -> errorMsg = err.message ?: "删除角色失败" }
                            busy = false
                        }
                    },
                ) { Text("删除", color = MaterialTheme.colorScheme.error) }
            },
            dismissButton = {
                TextButton(onClick = { deletingRole = null }) { Text("取消") }
            },
        )
    }

    // 发送测试邮件
    testingMail?.let { target ->
        AlertDialog(
            onDismissRequest = { testingMail = null },
            title = { Text("发送测试邮件") },
            text = {
                OutlinedTextField(
                    value = testMailRecipient,
                    onValueChange = { testMailRecipient = it },
                    singleLine = true,
                    label = { Text("收件邮箱") },
                    modifier = Modifier.fillMaxWidth(),
                )
            },
            confirmButton = {
                TextButton(
                    enabled = testMailRecipient.isNotBlank(),
                    onClick = {
                        val toEmail = testMailRecipient.trim()
                        testingMail = null
                        scope.launch {
                            busy = true
                            errorMsg = null
                            runCatching { apiClient.testConsoleMailAccount(target.id, toEmail) }
                                .onSuccess { updated ->
                                    mailAccounts = mailAccounts.map { if (it.id == updated.id) updated else it }
                                    feedback = "测试邮件已发送至 $toEmail"
                                }
                                .onFailure { err -> errorMsg = err.message ?: "测试发信失败" }
                            busy = false
                        }
                    },
                ) { Text("发送") }
            },
            dismissButton = {
                TextButton(onClick = { testingMail = null }) { Text("取消") }
            },
        )
    }

    // 删除邮箱确认
    deletingMail?.let { target ->
        AlertDialog(
            onDismissRequest = { deletingMail = null },
            title = { Text("删除发信账号") },
            text = { Text("确认删除发信账号「${target.name}」？") },
            confirmButton = {
                TextButton(
                    onClick = {
                        deletingMail = null
                        scope.launch {
                            busy = true
                            errorMsg = null
                            runCatching { apiClient.deleteConsoleMailAccount(target.id) }
                                .onSuccess {
                                    mailAccounts = mailAccounts.filterNot { it.id == target.id }
                                    feedback = "已删除发信账号 ${target.name}"
                                }
                                .onFailure { err -> errorMsg = err.message ?: "删除发信账号失败" }
                            busy = false
                        }
                    },
                ) { Text("删除", color = MaterialTheme.colorScheme.error) }
            },
            dismissButton = {
                TextButton(onClick = { deletingMail = null }) { Text("取消") }
            },
        )
    }

    // 新建/编辑公告
    if (creatingAnnouncement || editingAnnouncement != null) {
        val editing = editingAnnouncement
        var titleDraft by remember(editing) { mutableStateOf(editing?.title.orEmpty()) }
        var contentDraft by remember(editing) { mutableStateOf(editing?.content.orEmpty()) }
        var levelDraft by remember(editing) { mutableStateOf(editing?.level ?: "info") }
        var publishedDraft by remember(editing) { mutableStateOf(editing?.published ?: true) }

        AlertDialog(
            onDismissRequest = {
                creatingAnnouncement = false
                editingAnnouncement = null
            },
            title = { Text(if (editing == null) "新建公告" else "编辑公告") },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    OutlinedTextField(
                        value = titleDraft,
                        onValueChange = { titleDraft = it },
                        singleLine = true,
                        label = { Text("公告标题") },
                        modifier = Modifier.fillMaxWidth(),
                    )
                    OutlinedTextField(
                        value = contentDraft,
                        onValueChange = { contentDraft = it },
                        minLines = 3,
                        maxLines = 6,
                        label = { Text("公告内容") },
                        modifier = Modifier.fillMaxWidth(),
                    )
                    SingleChoiceSegmentedButtonRow(modifier = Modifier.fillMaxWidth()) {
                        val levels = listOf("info" to "通知", "warning" to "提醒", "critical" to "紧急")
                        levels.forEachIndexed { idx, (code, lbl) ->
                            SegmentedButton(
                                selected = levelDraft == code,
                                onClick = { levelDraft = code },
                                shape = SegmentedButtonDefaults.itemShape(index = idx, count = levels.size),
                                label = { Text(lbl, maxLines = 1) },
                            )
                        }
                    }
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.SpaceBetween,
                    ) {
                        Text("立即发布", style = MaterialTheme.typography.bodyMedium)
                        Switch(checked = publishedDraft, onCheckedChange = { publishedDraft = it })
                    }
                }
            },
            confirmButton = {
                TextButton(
                    enabled = titleDraft.isNotBlank() && contentDraft.isNotBlank(),
                    onClick = {
                        val t = titleDraft.trim()
                        val c = contentDraft.trim()
                        val l = levelDraft
                        val p = publishedDraft
                        creatingAnnouncement = false
                        editingAnnouncement = null
                        scope.launch {
                            busy = true
                            errorMsg = null
                            runCatching {
                                if (editing == null) {
                                    apiClient.createConsoleAnnouncement(
                                        CreateAnnouncementRequest(title = t, content = c, level = l, published = p),
                                    )
                                } else {
                                    apiClient.updateConsoleAnnouncement(
                                        UpdateAnnouncementRequest(id = editing.id, title = t, content = c, level = l, published = p),
                                    )
                                }
                            }.onSuccess { saved ->
                                announcements = if (editing == null) {
                                    listOf(saved) + announcements
                                } else {
                                    announcements.map { if (it.id == saved.id) saved else it }
                                }
                                feedback = if (editing == null) "已新建公告「$t」" else "已更新公告「$t」"
                            }.onFailure { err ->
                                errorMsg = err.message ?: "保存公告失败"
                            }
                            busy = false
                        }
                    },
                ) { Text("保存") }
            },
            dismissButton = {
                TextButton(
                    onClick = {
                        creatingAnnouncement = false
                        editingAnnouncement = null
                    },
                ) { Text("取消") }
            },
        )
    }

    // 删除公告确认
    deletingAnnouncement?.let { target ->
        AlertDialog(
            onDismissRequest = { deletingAnnouncement = null },
            title = { Text("删除公告") },
            text = { Text("确认删除公告「${target.title}」？") },
            confirmButton = {
                TextButton(
                    onClick = {
                        deletingAnnouncement = null
                        scope.launch {
                            busy = true
                            errorMsg = null
                            runCatching { apiClient.deleteConsoleAnnouncement(target.id) }
                                .onSuccess {
                                    announcements = announcements.filterNot { it.id == target.id }
                                    feedback = "已删除公告「${target.title}」"
                                }
                                .onFailure { err -> errorMsg = err.message ?: "删除公告失败" }
                            busy = false
                        }
                    },
                ) { Text("删除", color = MaterialTheme.colorScheme.error) }
            },
            dismissButton = {
                TextButton(onClick = { deletingAnnouncement = null }) { Text("取消") }
            },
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

@Composable
private fun StatusPill(
    label: String,
    active: Boolean,
) {
    Surface(
        shape = RoundedCornerShape(8.dp),
        color = if (active) {
            MaterialTheme.colorScheme.primaryContainer
        } else {
            MaterialTheme.colorScheme.surfaceContainerHigh
        },
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.labelSmall,
            color = if (active) {
                MaterialTheme.colorScheme.onPrimaryContainer
            } else {
                MaterialTheme.colorScheme.onSurfaceVariant
            },
            maxLines = 1,
            modifier = Modifier.padding(horizontal = 8.dp, vertical = 3.dp),
        )
    }
}
