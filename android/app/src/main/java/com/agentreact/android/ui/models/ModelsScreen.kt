package com.agentreact.android.ui.models

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Menu
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.agentreact.android.ui.theme.FeedbackBanners
import com.agentreact.android.ui.theme.LocalOnToggleTheme
import com.agentreact.android.ui.theme.SegmentedPillTabs
import com.agentreact.android.ui.theme.ThemeToggleButton

internal fun modelKindLabel(kind: String): String = when (kind) {
    "chat" -> "对话"
    "embedding" -> "向量"
    "rerank" -> "重排"
    "asr" -> "语音识别"
    "tts" -> "语音合成"
    "vision" -> "视觉"
    else -> kind
}

internal fun formatQuota(remaining: Long?, total: Long?, unit: String?, exhausted: Boolean): String? {
    if (exhausted) return "已耗尽"
    if (total == null || remaining == null) return null
    val suffix = when (unit) {
        "tokens" -> "tokens"
        "chars" -> "字"
        "seconds" -> "秒"
        else -> unit.orEmpty()
    }
    return "$remaining / $total $suffix".trim()
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ModelsScreen(
    viewModel: ModelsViewModel,
    onOpenDrawer: () -> Unit = {},
    embedded: Boolean = false,
    refreshTrigger: Int = 0,
    knowledgeEnabled: Boolean = true,
) {
    val uiState by viewModel.state.collectAsState()
    val console = uiState.console
    val busy = uiState.action.busy
    val canManage = console?.canManage == true
    val platformMap = remember(console) { console?.platforms.orEmpty().associateBy { it.id } }
    val modelMap = remember(console) { console?.models.orEmpty().associateBy { it.id } }
    val visibleRoles = remember(console, knowledgeEnabled) {
        console?.roles.orEmpty().filter { knowledgeEnabled || it.group != "knowledge" }
    }

    LaunchedEffect(refreshTrigger) {
        viewModel.reload(silent = refreshTrigger > 0 && console != null)
    }

    val content: @Composable (PaddingValues) -> Unit = { innerPadding ->
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(innerPadding)
                .padding(horizontal = 16.dp),
        ) {
            SegmentedPillTabs(
                items = ModelConsoleTab.entries,
                selectedItem = uiState.activeTab,
                labelProvider = { it.label },
                onSelect = viewModel::selectTab,
                modifier = Modifier.padding(vertical = 8.dp),
            )

            FeedbackBanners(
                notice = uiState.action.transientNotice,
                error = uiState.action.errorMessage,
                onDismissNotice = viewModel::dismissNotice,
                onDismissError = viewModel::dismissError,
            )

            if (uiState.loading && console == null) {
                Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                    CircularProgressIndicator()
                }
            } else if (console == null) {
                Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                    OutlinedButton(onClick = { viewModel.reload() }) { Text("重新加载") }
                }
            } else {
                when (uiState.activeTab) {
                    ModelConsoleTab.ROLES -> RolesTabSection(
                        roles = visibleRoles,
                        modelMap = modelMap,
                        canManage = canManage,
                        busy = busy,
                        onEditRole = { viewModel.openDialog(ModelsDialogState.EditRole(it)) },
                    )

                    ModelConsoleTab.MODELS -> ModelsTabSection(
                        data = console,
                        platformMap = platformMap,
                        canManage = canManage,
                        busy = busy,
                        onToggleEnabled = viewModel::toggleModelEnabled,
                        onCreateModel = { viewModel.openDialog(ModelsDialogState.CreateModel) },
                        onEditModel = { viewModel.openDialog(ModelsDialogState.EditModel(it)) },
                        onDeleteModel = { viewModel.openDialog(ModelsDialogState.DeleteModel(it)) },
                    )

                    ModelConsoleTab.PLATFORMS -> PlatformsTabSection(
                        data = console,
                        canManage = canManage,
                        busy = busy,
                        onImportBailian = viewModel::importBailianModels,
                        onTestPlatform = viewModel::testPlatformConnection,
                        onCreatePlatform = { viewModel.openDialog(ModelsDialogState.CreatePlatform) },
                        onEditPlatform = { viewModel.openDialog(ModelsDialogState.EditPlatform(it)) },
                        onDeletePlatform = { viewModel.openDialog(ModelsDialogState.DeletePlatform(it)) },
                    )
                }
            }
        }
    }

    if (embedded) {
        content(PaddingValues(0.dp))
    } else {
        Scaffold(
            topBar = {
                TopAppBar(
                    title = { Text("模型配置", fontWeight = FontWeight.SemiBold) },
                    navigationIcon = {
                        IconButton(onClick = onOpenDrawer) {
                            Icon(Icons.Rounded.Menu, contentDescription = "打开侧边栏")
                        }
                    },
                    actions = {
                        ThemeToggleButton(
                            onToggle = LocalOnToggleTheme.current,
                            size = 40.dp,
                            modifier = Modifier.padding(end = 4.dp),
                        )
                        IconButton(onClick = { viewModel.reload() }, enabled = !uiState.loading && !busy) {
                            Icon(Icons.Rounded.Refresh, contentDescription = "刷新")
                        }
                    },
                    colors = TopAppBarDefaults.topAppBarColors(containerColor = MaterialTheme.colorScheme.background),
                )
            },
            content = content,
        )
    }

    ModelsDialogHost(
        dialog = uiState.dialog,
        console = console,
        platformMap = platformMap,
        busy = busy,
        onDismiss = viewModel::dismissDialog,
        onSelectRoleModel = viewModel::setDefaultRole,
        onSavePlatform = viewModel::savePlatform,
        onDeletePlatform = viewModel::deletePlatform,
        onSaveModel = viewModel::saveModel,
        onDeleteModel = viewModel::deleteModel,
    )
}
