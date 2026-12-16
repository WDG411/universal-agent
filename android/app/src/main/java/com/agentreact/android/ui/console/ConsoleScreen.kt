package com.agentreact.android.ui.console

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.rounded.AdminPanelSettings
import androidx.compose.material.icons.rounded.Api
import androidx.compose.material.icons.rounded.BarChart
import androidx.compose.material.icons.rounded.Campaign
import androidx.compose.material.icons.rounded.Description
import androidx.compose.material.icons.rounded.Email
import androidx.compose.material.icons.rounded.GraphicEq
import androidx.compose.material.icons.rounded.Lock
import androidx.compose.material.icons.rounded.People
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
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
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.agentreact.android.core.network.AnnouncementItem
import com.agentreact.android.core.network.ConsolePermissionItem
import com.agentreact.android.core.network.ConsoleRoleItem
import com.agentreact.android.core.network.ConsoleUserItem
import com.agentreact.android.core.network.MailAccountItem
import com.agentreact.android.ui.console.tabs.AnalyticsTab
import com.agentreact.android.ui.console.tabs.AnnouncementsTab
import com.agentreact.android.ui.console.tabs.ApisTab
import com.agentreact.android.ui.console.tabs.MailTab
import com.agentreact.android.ui.console.tabs.PromptsTab
import com.agentreact.android.ui.console.tabs.RolesTab
import com.agentreact.android.ui.console.tabs.TtsTab
import com.agentreact.android.ui.console.tabs.UsersTab
import com.agentreact.android.ui.theme.FeedbackBanners
import com.agentreact.android.ui.theme.FlEmptyState
import com.agentreact.android.ui.theme.FlPillTabRow
import com.agentreact.android.ui.theme.LocalOnToggleTheme
import com.agentreact.android.ui.theme.ThemeToggleButton

private fun ConsoleTab.icon(): ImageVector = when (this) {
    ConsoleTab.ANALYTICS -> Icons.Rounded.BarChart
    ConsoleTab.USERS -> Icons.Rounded.People
    ConsoleTab.ROLES -> Icons.Rounded.AdminPanelSettings
    ConsoleTab.APIS -> Icons.Rounded.Api
    ConsoleTab.PROMPTS -> Icons.Rounded.Description
    ConsoleTab.TTS -> Icons.Rounded.GraphicEq
    ConsoleTab.MAIL -> Icons.Rounded.Email
    ConsoleTab.ANNOUNCEMENTS -> Icons.Rounded.Campaign
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ConsoleScreen(
    viewModel: ConsoleViewModel,
    permissions: Set<String>,
    currentUserId: Int?,
    knowledgeEnabled: Boolean = true,
    onBack: () -> Unit,
) {
    val uiState by viewModel.state.collectAsState()
    val visibleTabs = remember(permissions) {
        ConsoleTab.entries.filter { it.requiredPermission in permissions }
    }
    var activeTab by remember(visibleTabs) {
        mutableStateOf(visibleTabs.firstOrNull())
    }

    LaunchedEffect(activeTab, uiState.analyticsDays) {
        val tab = activeTab ?: return@LaunchedEffect
        viewModel.loadTab(tab, forceRefresh = false)
    }

    DisposableEffect(Unit) {
        onDispose { viewModel.stopTtsPolling() }
    }

    Scaffold(
        containerColor = MaterialTheme.colorScheme.background,
        topBar = {
            TopAppBar(
                colors = TopAppBarDefaults.topAppBarColors(containerColor = MaterialTheme.colorScheme.background),
                navigationIcon = {
                    IconButton(onClick = onBack) {
                        Icon(Icons.AutoMirrored.Rounded.ArrowBack, contentDescription = "返回工作台")
                    }
                },
                title = {
                    Text("系统控制台", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                },
                actions = {
                    ThemeToggleButton(
                        onToggle = LocalOnToggleTheme.current,
                        size = 40.dp,
                        modifier = Modifier.padding(end = 4.dp),
                    )
                    if (activeTab != null) {
                        IconButton(
                            onClick = { activeTab?.let { viewModel.loadTab(it, forceRefresh = true) } },
                            enabled = !uiState.loading && !uiState.action.busy,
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
            val currentTab = activeTab
            if (visibleTabs.isEmpty() || currentTab == null) {
                Box(
                    modifier = Modifier
                        .fillMaxSize()
                        .padding(24.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    FlEmptyState(
                        icon = Icons.Rounded.Lock,
                        title = "暂无可用的控制台模块权限",
                        subtitle = "当前账号未分配控制台管理权限，请联系管理员配置对应角色",
                        actionLabel = "返回工作台",
                        onAction = onBack,
                    )
                }
                return@Column
            }

            FlPillTabRow(
                items = visibleTabs,
                selectedItem = currentTab,
                labelProvider = { it.label },
                iconProvider = { it.icon() },
                onSelect = { tab ->
                    viewModel.clearFeedback()
                    activeTab = tab
                },
            )

            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.35f))

            Column(
                modifier = Modifier
                    .fillMaxSize()
                    .padding(horizontal = 16.dp),
            ) {
                FeedbackBanners(
                    notice = uiState.action.transientNotice,
                    error = uiState.action.errorMessage,
                    onDismissNotice = viewModel::dismissNotice,
                    onDismissError = viewModel::dismissError,
                    modifier = Modifier.padding(top = 8.dp),
                )

                Spacer(modifier = Modifier.height(8.dp))

                when (currentTab) {
                    ConsoleTab.ANALYTICS -> AnalyticsTab(
                        days = uiState.analyticsDays,
                        subTab = uiState.analyticsSubTab,
                        overview = uiState.analytics,
                        loading = uiState.loading,
                        knowledgeEnabled = knowledgeEnabled,
                        onSelectDays = viewModel::selectAnalyticsDays,
                        onSelectSubTab = viewModel::selectAnalyticsSubTab,
                        onReload = { viewModel.loadTab(ConsoleTab.ANALYTICS, forceRefresh = true) },
                    )

                    ConsoleTab.USERS -> UsersTab(
                        users = uiState.users,
                        canWrite = "console:users:write" in permissions,
                        currentUserId = currentUserId,
                        loading = uiState.loading,
                        busy = uiState.action.busy,
                        onToggleStatus = viewModel::setUserStatus,
                        onEditUser = { viewModel.openDialog(ConsoleDialogState.EditUser(it)) },
                        onRevokeSessions = viewModel::revokeUserSessions,
                        onDeleteUser = { viewModel.openDialog(ConsoleDialogState.DeleteUser(it)) },
                    )

                    ConsoleTab.ROLES -> RolesTab(
                        roles = uiState.roles,
                        canWrite = "console:roles:write" in permissions,
                        loading = uiState.loading,
                        busy = uiState.action.busy,
                        onCreateRole = { viewModel.openDialog(ConsoleDialogState.CreateRole) },
                        onEditRole = { viewModel.openDialog(ConsoleDialogState.EditRole(it)) },
                        onDeleteRole = { viewModel.openDialog(ConsoleDialogState.DeleteRole(it)) },
                    )

                    ConsoleTab.APIS -> ApisTab(
                        apis = uiState.apis,
                        canWrite = "console:apis:write" in permissions,
                        loading = uiState.loading,
                        busy = uiState.action.busy,
                        onToggleApi = viewModel::toggleApi,
                    )

                    ConsoleTab.PROMPTS -> PromptsTab(
                        prompts = uiState.prompts,
                        promptDrafts = uiState.promptDrafts,
                        loading = uiState.loading,
                        busy = uiState.action.busy,
                        onDraftChange = viewModel::updatePromptDraft,
                        onResetPrompt = viewModel::resetPrompt,
                        onSavePrompt = viewModel::updatePrompt,
                    )

                    ConsoleTab.TTS -> TtsTab(
                        ttsEngines = uiState.ttsEngines,
                        loading = uiState.loading,
                        busy = uiState.action.busy,
                        onSwitchEngine = viewModel::switchTtsEngine,
                        onPowerEngine = viewModel::powerTtsEngine,
                    )

                    ConsoleTab.MAIL -> MailTab(
                        mailAccounts = uiState.mailAccounts,
                        canWrite = "console:mail:write" in permissions,
                        loading = uiState.loading,
                        busy = uiState.action.busy,
                        onToggleMail = viewModel::toggleMailAccount,
                        onCreateMail = { viewModel.openDialog(ConsoleDialogState.CreateMail) },
                        onEditMail = { viewModel.openDialog(ConsoleDialogState.EditMail(it)) },
                        onTestMail = { viewModel.openDialog(ConsoleDialogState.TestMail(it)) },
                        onDeleteMail = { viewModel.openDialog(ConsoleDialogState.DeleteMail(it)) },
                    )

                    ConsoleTab.ANNOUNCEMENTS -> AnnouncementsTab(
                        announcements = uiState.announcements,
                        canWrite = "console:announcements:write" in permissions,
                        loading = uiState.loading,
                        busy = uiState.action.busy,
                        onToggleAnnouncement = viewModel::toggleAnnouncement,
                        onCreateAnnouncement = { viewModel.openDialog(ConsoleDialogState.CreateAnnouncement) },
                        onEditAnnouncement = { viewModel.openDialog(ConsoleDialogState.EditAnnouncement(it)) },
                        onDeleteAnnouncement = { viewModel.openDialog(ConsoleDialogState.DeleteAnnouncement(it)) },
                    )
                }
            }
        }
    }

    ConsoleDialogHost(
        dialog = uiState.dialog,
        currentUserId = currentUserId,
        availableRoles = uiState.roles,
        availablePermissions = uiState.permissions,
        onDismiss = viewModel::dismissDialog,
        onUpdateUser = viewModel::updateUser,
        onDeleteUser = viewModel::deleteUser,
        onSaveRole = viewModel::saveRole,
        onDeleteRole = viewModel::deleteRole,
        onSaveMail = viewModel::saveMailAccount,
        onTestMail = viewModel::testMailAccount,
        onDeleteMail = viewModel::deleteMailAccount,
        onSaveAnnouncement = viewModel::saveAnnouncement,
        onDeleteAnnouncement = viewModel::deleteAnnouncement,
    )
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun ConsoleDialogHost(
    dialog: ConsoleDialogState,
    currentUserId: Int?,
    availableRoles: List<ConsoleRoleItem>,
    availablePermissions: List<ConsolePermissionItem>,
    onDismiss: () -> Unit,
    onUpdateUser: (Int, String, String, String, String, String?) -> Unit,
    onDeleteUser: (ConsoleUserItem) -> Unit,
    onSaveRole: (ConsoleRoleItem?, String, String, String, List<String>) -> Unit,
    onDeleteRole: (ConsoleRoleItem) -> Unit,
    onSaveMail: (MailAccountItem?, String, String, Int, Boolean, String, String?, String, String, Boolean, Int) -> Unit,
    onTestMail: (MailAccountItem, String) -> Unit,
    onDeleteMail: (MailAccountItem) -> Unit,
    onSaveAnnouncement: (AnnouncementItem?, String, String, String, Boolean) -> Unit,
    onDeleteAnnouncement: (AnnouncementItem) -> Unit,
) {
    when (dialog) {
        ConsoleDialogState.None -> Unit

        is ConsoleDialogState.EditUser -> EditUserDialog(
            user = dialog.user,
            currentUserId = currentUserId,
            availableRoles = availableRoles,
            onDismiss = onDismiss,
            onSave = onUpdateUser,
        )

        is ConsoleDialogState.DeleteUser -> AlertDialog(
            onDismissRequest = onDismiss,
            title = { Text("删除用户") },
            text = { Text("确认删除用户「${dialog.user.username}」？此操作不可撤销") },
            confirmButton = {
                TextButton(onClick = { onDeleteUser(dialog.user) }) {
                    Text("删除", color = MaterialTheme.colorScheme.error)
                }
            },
            dismissButton = { TextButton(onClick = onDismiss) { Text("取消") } },
        )

        ConsoleDialogState.CreateRole,
        is ConsoleDialogState.EditRole,
        -> RoleEditorDialog(
            editing = (dialog as? ConsoleDialogState.EditRole)?.role,
            availablePermissions = availablePermissions,
            onDismiss = onDismiss,
            onSave = onSaveRole,
        )

        is ConsoleDialogState.DeleteRole -> AlertDialog(
            onDismissRequest = onDismiss,
            title = { Text("删除角色") },
            text = { Text("确认删除角色「${dialog.role.name}」(${dialog.role.code})？") },
            confirmButton = {
                TextButton(onClick = { onDeleteRole(dialog.role) }) {
                    Text("删除", color = MaterialTheme.colorScheme.error)
                }
            },
            dismissButton = { TextButton(onClick = onDismiss) { Text("取消") } },
        )

        ConsoleDialogState.CreateMail,
        is ConsoleDialogState.EditMail,
        -> MailAccountEditorDialog(
            editing = (dialog as? ConsoleDialogState.EditMail)?.account,
            onDismiss = onDismiss,
            onSave = onSaveMail,
        )

        is ConsoleDialogState.TestMail -> {
            var recipient by remember(dialog.account.id) { mutableStateOf(dialog.account.fromEmail) }
            AlertDialog(
                onDismissRequest = onDismiss,
                title = { Text("发送测试邮件") },
                text = {
                    OutlinedTextField(
                        value = recipient,
                        onValueChange = { recipient = it },
                        singleLine = true,
                        label = { Text("收件邮箱") },
                        modifier = Modifier.fillMaxWidth(),
                    )
                },
                confirmButton = {
                    TextButton(
                        enabled = recipient.isNotBlank(),
                        onClick = { onTestMail(dialog.account, recipient) },
                    ) { Text("发送") }
                },
                dismissButton = { TextButton(onClick = onDismiss) { Text("取消") } },
            )
        }

        is ConsoleDialogState.DeleteMail -> AlertDialog(
            onDismissRequest = onDismiss,
            title = { Text("删除发信账号") },
            text = { Text("确认删除发信账号「${dialog.account.name}」？") },
            confirmButton = {
                TextButton(onClick = { onDeleteMail(dialog.account) }) {
                    Text("删除", color = MaterialTheme.colorScheme.error)
                }
            },
            dismissButton = { TextButton(onClick = onDismiss) { Text("取消") } },
        )

        ConsoleDialogState.CreateAnnouncement,
        is ConsoleDialogState.EditAnnouncement,
        -> {
            val editing = (dialog as? ConsoleDialogState.EditAnnouncement)?.announcement
            var titleDraft by remember(editing) { mutableStateOf(editing?.title.orEmpty()) }
            var contentDraft by remember(editing) { mutableStateOf(editing?.content.orEmpty()) }
            var levelDraft by remember(editing) { mutableStateOf(editing?.level ?: "info") }
            var publishedDraft by remember(editing) { mutableStateOf(editing?.published ?: true) }
            AlertDialog(
                onDismissRequest = onDismiss,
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
                            val levels = listOf("info" to "通知", "warning" to "提醒", "important" to "重要")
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
                        onClick = { onSaveAnnouncement(editing, titleDraft, contentDraft, levelDraft, publishedDraft) },
                    ) { Text("保存") }
                },
                dismissButton = { TextButton(onClick = onDismiss) { Text("取消") } },
            )
        }

        is ConsoleDialogState.DeleteAnnouncement -> AlertDialog(
            onDismissRequest = onDismiss,
            title = { Text("删除公告") },
            text = { Text("确认删除公告「${dialog.announcement.title}」？") },
            confirmButton = {
                TextButton(onClick = { onDeleteAnnouncement(dialog.announcement) }) {
                    Text("删除", color = MaterialTheme.colorScheme.error)
                }
            },
            dismissButton = { TextButton(onClick = onDismiss) { Text("取消") } },
        )
    }
}

@Composable
internal fun ConsoleStatusPill(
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
            fontWeight = FontWeight.Medium,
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
