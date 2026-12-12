package com.agentreact.android.ui.settings

import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.KeyboardArrowLeft
import androidx.compose.material.icons.automirrored.rounded.KeyboardArrowRight
import androidx.compose.material.icons.automirrored.rounded.Logout
import androidx.compose.material.icons.automirrored.rounded.MenuBook
import androidx.compose.material.icons.automirrored.rounded.VolumeUp
import androidx.compose.material.icons.rounded.AccountCircle
import androidx.compose.material.icons.rounded.AdminPanelSettings
import androidx.compose.material.icons.rounded.BrightnessAuto
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.Cloud
import androidx.compose.material.icons.rounded.ColorLens
import androidx.compose.material.icons.rounded.DarkMode
import androidx.compose.material.icons.rounded.DeleteOutline
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.Memory
import androidx.compose.material.icons.rounded.GraphicEq
import androidx.compose.material.icons.rounded.Info
import androidx.compose.material.icons.rounded.LightMode
import androidx.compose.material.icons.rounded.Mic
import androidx.compose.material.icons.rounded.PersonOutline
import androidx.compose.material.icons.rounded.RecordVoiceOver
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.Speed
import androidx.compose.material.icons.rounded.Stop
import androidx.compose.material.icons.rounded.SystemUpdate
import androidx.compose.material.icons.rounded.Tune
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CenterAlignedTopAppBar
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilledTonalIconButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.IconButtonDefaults
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Slider
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.agentreact.android.BuildConfig
import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.KnowledgeBaseItem
import com.agentreact.android.core.network.ThemeMode
import com.agentreact.android.core.network.VoiceTransportMode
import com.agentreact.android.core.network.VoiceConfiguration
import com.agentreact.android.core.update.UpdateInfo
import com.agentreact.android.core.update.UpdateState
import com.agentreact.android.core.voice.LocalVoiceModelManager
import com.agentreact.android.core.voice.LocalVoiceStorageState
import com.agentreact.android.data.repository.VoiceConfigRepository
import com.agentreact.android.ui.knowledge.KnowledgeScreen
import com.agentreact.android.ui.knowledge.KnowledgeViewModel
import com.agentreact.android.ui.models.ModelsScreen
import com.agentreact.android.ui.models.ModelsViewModel
import com.agentreact.android.ui.theme.ACCENT_PALETTE_OPTIONS
import com.agentreact.android.ui.theme.FlPickerField
import com.agentreact.android.ui.theme.FlSettingRow
import com.agentreact.android.ui.theme.FlSheetSearchBar
import com.agentreact.android.ui.theme.FlTonalCard
import java.io.File

private enum class SettingsSubPage(val title: String) {
    HOME("设置"),
    ACCOUNT("账号与服务"),
    MODELS("模型控制台"),
    KNOWLEDGE("知识库"),
    APPEARANCE("外观"),
    VOICE("语音与朗读音色"),
    UPDATE("检查更新"),
}

private enum class VoicePickerSheet {
    NONE,
    ASR,
    SYSTEM_VOICE,
    CUSTOM_VOICE,
}

data class SettingsUiState(
    val prefs: AppPreferences,
    val knowledgeBases: List<KnowledgeBaseItem>,
    val voiceConfig: VoiceConfiguration?,
    val selectedVoiceUnavailableReason: String? = null,
    val statusMessage: String?,
    val preview: VoicePreviewUiState,
    val updateState: UpdateState,
    val canAccessConsole: Boolean = false,
    val localVoice: LocalVoiceStorageState = LocalVoiceStorageState(),
)

data class SettingsActions(
    val onBack: () -> Unit,
    val onToggleKb: (String) -> Unit,
    val onRefreshAll: () -> Unit,
    val onSaveServerUrl: (String) -> Unit,
    val onLogout: () -> Unit,
    val onSelectAsr: (asrId: String) -> Unit,
    val onSelectVoice: (voiceId: String, isSystem: Boolean) -> Unit,
    val onPreviewVoice: (voiceId: String, isSystem: Boolean) -> Unit,
    val onStopPreview: () -> Unit,
    val onSelectSpeed: (Float) -> Unit,
    val onSelectThemeMode: (ThemeMode) -> Unit,
    val onToggleDynamicColor: (Boolean) -> Unit,
    val onToggleAmoledBlack: (Boolean) -> Unit,
    val onSelectAccentKey: (String) -> Unit,
    val onToggleAutoDownloadUpdates: (Boolean) -> Unit,
    val onCheckUpdate: () -> Unit,
    val onDownloadUpdate: (UpdateInfo) -> Unit,
    val onInstallUpdate: (File) -> Unit,
    val onOpenConsole: () -> Unit = {},
    val onSelectVoiceTransportMode: (VoiceTransportMode) -> Unit = {},
    val onToggleLocalAsr: (Boolean) -> Unit = {},
    val onToggleLocalTts: (Boolean) -> Unit = {},
    val onDownloadAsrModel: () -> Unit = {},
    val onDeleteAsrModel: () -> Unit = {},
    val onDownloadVoiceModel: (voiceId: String, voiceName: String) -> Unit = { _, _ -> },
    val onDeleteVoiceModel: (voiceId: String) -> Unit = {},
    val onCancelModelDownload: () -> Unit = {},
    val onClearLocalModels: () -> Unit = {},
)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SettingsScreen(
    uiState: SettingsUiState,
    actions: SettingsActions,
    modelsViewModel: ModelsViewModel,
    knowledgeViewModel: KnowledgeViewModel,
) {
    val prefs = uiState.prefs
    val voiceConfig = uiState.voiceConfig
    val preview = uiState.preview
    val updateState = uiState.updateState

    var activeSubPage by remember { mutableStateOf(SettingsSubPage.HOME) }
    var modelsRefreshTick by remember { mutableIntStateOf(0) }
    var serverDraft by remember(prefs.serverUrl) { mutableStateOf(prefs.serverUrl) }
    var editingServer by remember { mutableStateOf(false) }
    var activeSheet by remember { mutableStateOf(VoicePickerSheet.NONE) }
    var showLogoutDialog by remember { mutableStateOf(false) }

    val asrModels = voiceConfig?.asrModels.orEmpty()
    val systemVoices = voiceConfig?.systemVoices.orEmpty()
    val allCustomVoices = voiceConfig?.voices.orEmpty()

    val activeAsr = remember(prefs.selectedAsrId, asrModels) {
        asrModels.find { it.id == prefs.selectedAsrId }
    }
    val activeSystemVoice = remember(prefs.selectedVoiceId, prefs.selectedVoiceIsSystem, systemVoices) {
        if (prefs.selectedVoiceIsSystem) systemVoices.find { it.id == prefs.selectedVoiceId } else null
    }
    val activeCustomVoice = remember(prefs.selectedVoiceId, prefs.selectedVoiceIsSystem, allCustomVoices) {
        if (!prefs.selectedVoiceIsSystem) allCustomVoices.find { it.id == prefs.selectedVoiceId } else null
    }

    val voiceUnavailableReason = remember(uiState.selectedVoiceUnavailableReason, voiceConfig, prefs.selectedVoiceId, prefs.selectedVoiceIsSystem) {
        uiState.selectedVoiceUnavailableReason ?: VoiceConfigRepository.validateSelectedVoice(voiceConfig, prefs)
    }
    val activeVoiceLabel = remember(activeSystemVoice, activeCustomVoice, prefs.selectedVoiceId, voiceUnavailableReason) {
        activeSystemVoice?.label
            ?: activeCustomVoice?.name
            ?: if (voiceUnavailableReason != null) "当前音色不可用" else prefs.selectedVoiceId.ifBlank { "未选择" }
    }

    val themeModeShortLabel = when (prefs.themeMode) {
        ThemeMode.SYSTEM -> "系统"
        ThemeMode.LIGHT -> "浅色"
        ThemeMode.DARK -> "深色"
    }

    val leaveSubPage = {
        if (activeSubPage == SettingsSubPage.VOICE) {
            actions.onStopPreview()
        }
        activeSubPage = SettingsSubPage.HOME
    }

    BackHandler(enabled = activeSubPage != SettingsSubPage.HOME) {
        leaveSubPage()
    }

    Scaffold(
        containerColor = MaterialTheme.colorScheme.background,
        topBar = {
            CenterAlignedTopAppBar(
                colors = TopAppBarDefaults.centerAlignedTopAppBarColors(
                    containerColor = MaterialTheme.colorScheme.background,
                ),
                navigationIcon = {
                    FilledTonalIconButton(
                        onClick = {
                            if (activeSubPage == SettingsSubPage.HOME) {
                                actions.onBack()
                            } else {
                                leaveSubPage()
                            }
                        },
                        modifier = Modifier
                            .padding(start = 12.dp)
                            .size(36.dp),
                        colors = IconButtonDefaults.filledTonalIconButtonColors(
                            containerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
                            contentColor = MaterialTheme.colorScheme.onSurface,
                        ),
                    ) {
                        Icon(
                            imageVector = Icons.AutoMirrored.Rounded.KeyboardArrowLeft,
                            contentDescription = if (activeSubPage == SettingsSubPage.HOME) "返回工作台" else "返回设置",
                            modifier = Modifier.size(22.dp),
                        )
                    }
                },
                title = {
                    Text(
                        text = activeSubPage.title,
                        style = MaterialTheme.typography.titleMedium,
                        fontWeight = FontWeight.SemiBold,
                    )
                },
                actions = {
                    if (activeSubPage == SettingsSubPage.MODELS || activeSubPage == SettingsSubPage.KNOWLEDGE) {
                        IconButton(
                            onClick = {
                                if (activeSubPage == SettingsSubPage.MODELS) {
                                    modelsRefreshTick += 1
                                }
                                actions.onRefreshAll()
                            },
                        ) {
                            Icon(Icons.Rounded.Refresh, contentDescription = "刷新")
                        }
                    }
                },
            )
        },
    ) { innerPadding ->
        Box(
            modifier = Modifier
                .fillMaxSize()
                .padding(innerPadding),
        ) {
            when (activeSubPage) {
                SettingsSubPage.HOME -> {
                    LazyColumn(
                        modifier = Modifier.fillMaxSize(),
                        contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 36.dp),
                        verticalArrangement = Arrangement.spacedBy(18.dp),
                    ) {
                        item {
                            SettingsGroupSection(label = "账户") {
                                SettingsListRow(
                                    icon = Icons.Rounded.PersonOutline,
                                    title = "账号与服务",
                                    trailingText = prefs.username.ifBlank { "已登录" },
                                    onClick = { activeSubPage = SettingsSubPage.ACCOUNT },
                                )
                                SettingsRowDivider()
                                SettingsListRow(
                                    icon = Icons.Rounded.Tune,
                                    title = "模型控制台",
                                    onClick = { activeSubPage = SettingsSubPage.MODELS },
                                )
                                SettingsRowDivider()
                                SettingsListRow(
                                    icon = Icons.AutoMirrored.Rounded.MenuBook,
                                    title = "知识库管理",
                                    trailingText = "${uiState.knowledgeBases.size} 个",
                                    onClick = { activeSubPage = SettingsSubPage.KNOWLEDGE },
                                )
                                if (uiState.canAccessConsole) {
                                    SettingsRowDivider()
                                    SettingsListRow(
                                        icon = Icons.Rounded.AdminPanelSettings,
                                        title = "系统控制台",
                                        onClick = actions.onOpenConsole,
                                    )
                                }
                            }
                        }

                        item {
                            SettingsGroupSection(label = "应用") {
                                SettingsListRow(
                                    icon = Icons.Rounded.LightMode,
                                    title = "外观",
                                    trailingText = themeModeShortLabel,
                                    onClick = { activeSubPage = SettingsSubPage.APPEARANCE },
                                )
                            }
                        }

                        item {
                            SettingsGroupSection(label = "语音") {
                                SettingsListRow(
                                    icon = Icons.AutoMirrored.Rounded.VolumeUp,
                                    title = "朗读音色与识别",
                                    trailingText = activeVoiceLabel,
                                    onClick = { activeSubPage = SettingsSubPage.VOICE },
                                )
                            }
                        }

                        item {
                            SettingsGroupSection(label = "关于") {
                                SettingsListRow(
                                    icon = Icons.Rounded.Info,
                                    title = "检查更新",
                                    trailingText = "${BuildConfig.VERSION_NAME}(${BuildConfig.VERSION_CODE})",
                                    onClick = { activeSubPage = SettingsSubPage.UPDATE },
                                )
                            }
                        }

                        item {
                            SettingsGroupCard {
                                Row(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .clickable { showLogoutDialog = true }
                                        .padding(horizontal = 16.dp, vertical = 15.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Icon(
                                        imageVector = Icons.AutoMirrored.Rounded.Logout,
                                        contentDescription = null,
                                        tint = MaterialTheme.colorScheme.error,
                                        modifier = Modifier.size(22.dp),
                                    )
                                    Spacer(modifier = Modifier.width(14.dp))
                                    Text(
                                        text = "退出登录",
                                        style = MaterialTheme.typography.bodyLarge,
                                        color = MaterialTheme.colorScheme.error,
                                        fontWeight = FontWeight.Medium,
                                    )
                                }
                            }
                        }
                    }
                }

                SettingsSubPage.ACCOUNT -> {
                    LazyColumn(
                        modifier = Modifier.fillMaxSize(),
                        contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 12.dp, bottom = 36.dp),
                        verticalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        item {
                            FlTonalCard(modifier = Modifier.fillMaxWidth()) {
                                FlSettingRow(
                                    icon = Icons.Rounded.AccountCircle,
                                    title = prefs.username.ifBlank { "已登录账号" },
                                    subtitle = "已连接，对话与知识库同步中",
                                )
                                HorizontalDivider(
                                    modifier = Modifier.padding(vertical = 8.dp),
                                    color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.45f),
                                )
                                FlSettingRow(
                                    icon = Icons.Rounded.Cloud,
                                    title = "服务端地址（IPv6 优先）",
                                    subtitle = prefs.serverUrl,
                                    trailing = {
                                        TextButton(onClick = { editingServer = !editingServer }) {
                                            Text(if (editingServer) "收起" else "修改")
                                        }
                                    },
                                )
                                AnimatedVisibility(visible = editingServer) {
                                    Column(modifier = Modifier.padding(top = 6.dp)) {
                                        OutlinedTextField(
                                            value = serverDraft,
                                            onValueChange = { serverDraft = it },
                                            singleLine = true,
                                            shape = RoundedCornerShape(14.dp),
                                            label = { Text("后端 URL（如 https://agent.wdg.ccwu.cc）") },
                                            modifier = Modifier.fillMaxWidth(),
                                        )
                                        Spacer(modifier = Modifier.height(8.dp))
                                        Button(
                                            onClick = {
                                                actions.onSaveServerUrl(serverDraft)
                                                editingServer = false
                                            },
                                            shape = RoundedCornerShape(14.dp),
                                            modifier = Modifier.fillMaxWidth(),
                                        ) {
                                            Text("保存服务端地址")
                                        }
                                    }
                                }
                                if (!uiState.statusMessage.isNullOrBlank()) {
                                    Spacer(modifier = Modifier.height(6.dp))
                                    Text(
                                        text = uiState.statusMessage,
                                        style = MaterialTheme.typography.bodySmall,
                                        color = MaterialTheme.colorScheme.primary,
                                    )
                                }
                            }
                        }
                    }
                }

                SettingsSubPage.MODELS -> ModelsScreen(
                    viewModel = modelsViewModel,
                    onOpenDrawer = {},
                    embedded = true,
                    refreshTrigger = modelsRefreshTick,
                )

                SettingsSubPage.KNOWLEDGE -> KnowledgeScreen(
                    viewModel = knowledgeViewModel,
                    knowledgeBases = uiState.knowledgeBases,
                    mountedKbIds = prefs.mountedKbIds,
                    onToggleKb = actions.onToggleKb,
                    embedded = true,
                )

                SettingsSubPage.APPEARANCE -> {
                    val accentRows = remember { ACCENT_PALETTE_OPTIONS.chunked(3) }
                    LazyColumn(
                        modifier = Modifier.fillMaxSize(),
                        contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 12.dp, bottom = 36.dp),
                        verticalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        item {
                            FlTonalCard(modifier = Modifier.fillMaxWidth()) {
                                FlSettingRow(
                                    icon = Icons.Rounded.ColorLens,
                                    title = "跟随系统壁纸取色",
                                    subtitle = "Android 12+ 自动采用系统 Material You 主题色",
                                    trailing = {
                                        Switch(
                                            checked = prefs.dynamicColor,
                                            onCheckedChange = actions.onToggleDynamicColor,
                                        )
                                    },
                                )

                                AnimatedVisibility(visible = !prefs.dynamicColor) {
                                    Column(
                                        modifier = Modifier
                                            .fillMaxWidth()
                                            .padding(horizontal = 4.dp, vertical = 6.dp),
                                        verticalArrangement = Arrangement.spacedBy(8.dp),
                                    ) {
                                        accentRows.forEach { rowOptions ->
                                            Row(
                                                modifier = Modifier.fillMaxWidth(),
                                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                                            ) {
                                                rowOptions.forEach { option ->
                                                    val picked = prefs.accentKey == option.key
                                                    val bgColor by animateColorAsState(
                                                        targetValue = if (picked) {
                                                            MaterialTheme.colorScheme.primaryContainer
                                                        } else {
                                                            MaterialTheme.colorScheme.surfaceContainer
                                                        },
                                                        animationSpec = tween(180),
                                                        label = "accent_bg",
                                                    )
                                                    Surface(
                                                        shape = RoundedCornerShape(14.dp),
                                                        color = bgColor,
                                                        border = if (picked) {
                                                            BorderStroke(1.2.dp, MaterialTheme.colorScheme.primary.copy(alpha = 0.55f))
                                                        } else {
                                                            BorderStroke(0.6.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.25f))
                                                        },
                                                        modifier = Modifier
                                                            .weight(1f)
                                                            .clip(RoundedCornerShape(14.dp))
                                                            .clickable { actions.onSelectAccentKey(option.key) },
                                                    ) {
                                                        Row(
                                                            modifier = Modifier.padding(horizontal = 10.dp, vertical = 9.dp),
                                                            verticalAlignment = Alignment.CenterVertically,
                                                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                                                        ) {
                                                            Box(
                                                                modifier = Modifier
                                                                    .size(20.dp)
                                                                    .clip(CircleShape)
                                                                    .background(option.previewColor),
                                                                contentAlignment = Alignment.Center,
                                                            ) {
                                                                if (picked) {
                                                                    Icon(
                                                                        imageVector = Icons.Rounded.Check,
                                                                        contentDescription = null,
                                                                        tint = MaterialTheme.colorScheme.onPrimary,
                                                                        modifier = Modifier.size(13.dp),
                                                                    )
                                                                }
                                                            }
                                                            Text(
                                                                text = option.label,
                                                                style = MaterialTheme.typography.labelMedium,
                                                                fontWeight = if (picked) FontWeight.SemiBold else FontWeight.Medium,
                                                                color = if (picked) {
                                                                    MaterialTheme.colorScheme.onPrimaryContainer
                                                                } else {
                                                                    MaterialTheme.colorScheme.onSurface
                                                                },
                                                                maxLines = 1,
                                                                overflow = TextOverflow.Ellipsis,
                                                            )
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }

                                HorizontalDivider(
                                    modifier = Modifier.padding(vertical = 8.dp),
                                    color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.45f),
                                )

                                FlSettingRow(
                                    icon = Icons.Rounded.DarkMode,
                                    title = "纯黑 OLED 模式",
                                    subtitle = "深色模式下使用纯黑背景更省电",
                                    trailing = {
                                        Switch(
                                            checked = prefs.amoledPureBlack,
                                            onCheckedChange = actions.onToggleAmoledBlack,
                                        )
                                    },
                                )

                                Spacer(modifier = Modifier.height(10.dp))

                                val themeCards = listOf(
                                    Triple(ThemeMode.SYSTEM, "跟随系统", Icons.Rounded.BrightnessAuto),
                                    Triple(ThemeMode.LIGHT, "浅色模式", Icons.Rounded.LightMode),
                                    Triple(ThemeMode.DARK, "深色模式", Icons.Rounded.DarkMode),
                                )
                                Row(
                                    modifier = Modifier.fillMaxWidth(),
                                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                                ) {
                                    themeCards.forEach { (mode, label, icon) ->
                                        val selected = prefs.themeMode == mode
                                        val cardBg by animateColorAsState(
                                            targetValue = if (selected) {
                                                MaterialTheme.colorScheme.primaryContainer
                                            } else {
                                                MaterialTheme.colorScheme.surfaceContainer
                                            },
                                            animationSpec = tween(180),
                                            label = "theme_mode_bg",
                                        )
                                        val cardFg by animateColorAsState(
                                            targetValue = if (selected) {
                                                MaterialTheme.colorScheme.onPrimaryContainer
                                            } else {
                                                MaterialTheme.colorScheme.onSurfaceVariant
                                            },
                                            animationSpec = tween(180),
                                            label = "theme_mode_fg",
                                        )
                                        Surface(
                                            shape = RoundedCornerShape(14.dp),
                                            color = cardBg,
                                            border = if (selected) {
                                                BorderStroke(1.2.dp, MaterialTheme.colorScheme.primary.copy(alpha = 0.55f))
                                            } else {
                                                BorderStroke(0.6.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.25f))
                                            },
                                            modifier = Modifier
                                                .weight(1f)
                                                .clip(RoundedCornerShape(14.dp))
                                                .clickable { actions.onSelectThemeMode(mode) },
                                        ) {
                                            Column(
                                                modifier = Modifier.padding(vertical = 10.dp, horizontal = 6.dp),
                                                horizontalAlignment = Alignment.CenterHorizontally,
                                                verticalArrangement = Arrangement.spacedBy(5.dp),
                                            ) {
                                                Icon(
                                                    imageVector = icon,
                                                    contentDescription = null,
                                                    tint = cardFg,
                                                    modifier = Modifier.size(20.dp),
                                                )
                                                Text(
                                                    text = label,
                                                    style = MaterialTheme.typography.labelSmall,
                                                    fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium,
                                                    color = cardFg,
                                                    maxLines = 1,
                                                )
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                SettingsSubPage.VOICE -> {
                    LazyColumn(
                        modifier = Modifier.fillMaxSize(),
                        contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 12.dp, bottom = 36.dp),
                        verticalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        if (!voiceUnavailableReason.isNullOrBlank()) {
                            item {
                                Surface(
                                    shape = RoundedCornerShape(16.dp),
                                    color = MaterialTheme.colorScheme.errorContainer,
                                    modifier = Modifier.fillMaxWidth(),
                                ) {
                                    Row(
                                        modifier = Modifier
                                            .fillMaxWidth()
                                            .padding(horizontal = 14.dp, vertical = 12.dp),
                                        verticalAlignment = Alignment.CenterVertically,
                                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                                    ) {
                                        Text(
                                            text = voiceUnavailableReason,
                                            style = MaterialTheme.typography.bodySmall,
                                            color = MaterialTheme.colorScheme.onErrorContainer,
                                            modifier = Modifier.weight(1f),
                                        )
                                        TextButton(onClick = actions.onRefreshAll) {
                                            Text("刷新")
                                        }
                                    }
                                }
                            }
                        }
                        item {
                            FlTonalCard(modifier = Modifier.fillMaxWidth()) {
                                FlSettingRow(
                                    icon = Icons.Rounded.Mic,
                                    title = "语音识别模型（ASR）",
                                    subtitle = "用于转写实时语音输入",
                                )
                                FlPickerField(
                                    value = activeAsr?.label ?: prefs.selectedAsrId,
                                    placeholder = if (asrModels.isEmpty()) "尚未配置" else "请选择识别模型",
                                    badge = if (activeAsr?.isFree == true) "免费" else null,
                                    enabled = asrModels.isNotEmpty(),
                                    onClick = { activeSheet = VoicePickerSheet.ASR },
                                    modifier = Modifier.fillMaxWidth(),
                                )

                                HorizontalDivider(
                                    modifier = Modifier.padding(vertical = 12.dp),
                                    color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.45f),
                                )

                                FlSettingRow(
                                    icon = Icons.Rounded.Speed,
                                    title = "播报语速",
                                    subtitle = "${"%.1f".format(prefs.speechSpeed)}x",
                                )
                                Slider(
                                    value = prefs.speechSpeed,
                                    onValueChange = actions.onSelectSpeed,
                                    valueRange = 0.8f..1.4f,
                                    steps = 5,
                                )

                                HorizontalDivider(
                                    modifier = Modifier.padding(vertical = 10.dp),
                                    color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.45f),
                                )

                                FlSettingRow(
                                    icon = Icons.Rounded.RecordVoiceOver,
                                    title = "系统播报音色",
                                    subtitle = if (activeSystemVoice != null) "当前生效中" else "点击选择系统音色",
                                )
                                if (systemVoices.isNotEmpty()) {
                                    val sysId = activeSystemVoice?.id
                                    val sysLoading = sysId != null && preview.loadingVoiceId == sysId
                                    val sysPlaying = sysId != null && preview.playingVoiceId == sysId
                                    Row(
                                        modifier = Modifier.fillMaxWidth(),
                                        verticalAlignment = Alignment.CenterVertically,
                                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                                    ) {
                                        FlPickerField(
                                            value = activeSystemVoice?.label.orEmpty(),
                                            placeholder = "选择系统音色（共 ${systemVoices.size} 个）",
                                            badge = if (activeSystemVoice?.isFree == true) "免费" else null,
                                            onClick = { activeSheet = VoicePickerSheet.SYSTEM_VOICE },
                                            modifier = Modifier.weight(1f),
                                        )
                                        if (sysId != null) {
                                            VoicePreviewIconButton(
                                                isLoading = sysLoading,
                                                isPlaying = sysPlaying,
                                                onClick = {
                                                    if (sysLoading || sysPlaying) actions.onStopPreview() else actions.onPreviewVoice(sysId, true)
                                                },
                                            )
                                        }
                                    }
                                }

                                if (allCustomVoices.isNotEmpty()) {
                                    HorizontalDivider(
                                        modifier = Modifier.padding(vertical = 12.dp),
                                        color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.45f),
                                    )
                                    val readyCount = allCustomVoices.count { it.status == "ready" }
                                    FlSettingRow(
                                        icon = Icons.Rounded.GraphicEq,
                                        title = "我的专属音色",
                                        subtitle = if (activeCustomVoice != null) "当前生效中" else "共 $readyCount 个就绪音色",
                                    )
                                    val customId = activeCustomVoice?.id
                                    val customReady = activeCustomVoice?.status == "ready"
                                    val customLoading = customId != null && preview.loadingVoiceId == customId
                                    val customPlaying = customId != null && preview.playingVoiceId == customId
                                    Row(
                                        modifier = Modifier.fillMaxWidth(),
                                        verticalAlignment = Alignment.CenterVertically,
                                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                                    ) {
                                        FlPickerField(
                                            value = activeCustomVoice?.name.orEmpty(),
                                            placeholder = "选择专属音色（共 ${allCustomVoices.size} 个）",
                                            badge = activeCustomVoice?.let { if (it.isLocal) "自有" else "复刻" },
                                            onClick = { activeSheet = VoicePickerSheet.CUSTOM_VOICE },
                                            modifier = Modifier.weight(1f),
                                        )
                                        if (customId != null && customReady) {
                                            VoicePreviewIconButton(
                                                isLoading = customLoading,
                                                isPlaying = customPlaying,
                                                onClick = {
                                                    if (customLoading || customPlaying) actions.onStopPreview() else actions.onPreviewVoice(customId, false)
                                                },
                                            )
                                        }
                                    }
                                }

                                if (!preview.error.isNullOrBlank()) {
                                    Spacer(modifier = Modifier.height(8.dp))
                                    Surface(
                                        shape = RoundedCornerShape(12.dp),
                                        color = MaterialTheme.colorScheme.errorContainer,
                                        modifier = Modifier.fillMaxWidth(),
                                    ) {
                                        Text(
                                            text = preview.error,
                                            style = MaterialTheme.typography.bodySmall,
                                            color = MaterialTheme.colorScheme.onErrorContainer,
                                            modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
                                        )
                                    }
                                }
                            }
                        }

                        item {
                            val localVoice = uiState.localVoice
                            val downloadableOnnxVoices = remember(allCustomVoices) {
                                allCustomVoices.filter { it.isLocal && it.status == "ready" }
                            }
                            FlTonalCard(modifier = Modifier.fillMaxWidth()) {
                                FlSettingRow(
                                    icon = Icons.Rounded.Memory,
                                    title = "端侧语音引擎（离线低延迟）",
                                    subtitle = if (localVoice.runtimeLinked) {
                                        "已就绪 · 本地缓存 ${LocalVoiceModelManager.formatByteSize(localVoice.totalSizeBytes)}"
                                    } else {
                                        "未链接原生 AAR（自动回退云端） · 缓存 ${LocalVoiceModelManager.formatByteSize(localVoice.totalSizeBytes)}"
                                    },
                                )

                                if (localVoice.isDownloading) {
                                    Spacer(modifier = Modifier.height(8.dp))
                                    Row(
                                        modifier = Modifier.fillMaxWidth(),
                                        verticalAlignment = Alignment.CenterVertically,
                                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                                    ) {
                                        Column(modifier = Modifier.weight(1f)) {
                                            Text(
                                                text = localVoice.downloadLabel ?: "正在下载模型…",
                                                style = MaterialTheme.typography.labelMedium,
                                                color = MaterialTheme.colorScheme.primary,
                                                maxLines = 1,
                                                overflow = TextOverflow.Ellipsis,
                                            )
                                            Spacer(modifier = Modifier.height(4.dp))
                                            val prog = localVoice.downloadProgress
                                            if (prog != null) {
                                                LinearProgressIndicator(
                                                    progress = { prog },
                                                    modifier = Modifier.fillMaxWidth(),
                                                )
                                            } else {
                                                LinearProgressIndicator(modifier = Modifier.fillMaxWidth())
                                            }
                                        }
                                        TextButton(onClick = actions.onCancelModelDownload) {
                                            Text("取消")
                                        }
                                    }
                                }

                                if (!localVoice.error.isNullOrBlank()) {
                                    Spacer(modifier = Modifier.height(8.dp))
                                    Surface(
                                        shape = RoundedCornerShape(12.dp),
                                        color = MaterialTheme.colorScheme.errorContainer,
                                        modifier = Modifier.fillMaxWidth(),
                                    ) {
                                        Text(
                                            text = localVoice.error,
                                            style = MaterialTheme.typography.bodySmall,
                                            color = MaterialTheme.colorScheme.onErrorContainer,
                                            modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
                                        )
                                    }
                                }

                                HorizontalDivider(
                                    modifier = Modifier.padding(vertical = 10.dp),
                                    color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.45f),
                                )

                                // 实时通话传输通道（LiveKit WebRTC / WebSocket 兼容）
                                FlSettingRow(
                                    icon = Icons.Rounded.GraphicEq,
                                    title = "通话传输通道",
                                    subtitle = when (prefs.voiceTransportMode) {
                                        VoiceTransportMode.AUTO -> "自动优先 LiveKit WebRTC（不可用自动回退 WS）"
                                        VoiceTransportMode.WEBRTC -> "强制使用 LiveKit WebRTC（不回退 WS，原生 AEC3/降噪）"
                                        VoiceTransportMode.WS -> "强制使用经典 WebSocket 通道"
                                    },
                                )
                                Row(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .padding(top = 6.dp, bottom = 4.dp),
                                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                                ) {
                                    listOf(
                                        VoiceTransportMode.AUTO to "自动",
                                        VoiceTransportMode.WEBRTC to "WebRTC",
                                        VoiceTransportMode.WS to "WS",
                                    ).forEach { (mode, label) ->
                                        FilterChip(
                                            selected = prefs.voiceTransportMode == mode,
                                            onClick = { actions.onSelectVoiceTransportMode(mode) },
                                            label = { Text(label) },
                                            modifier = Modifier.weight(1f),
                                        )
                                    }
                                }

                                HorizontalDivider(
                                    modifier = Modifier.padding(vertical = 10.dp),
                                    color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.45f),
                                )

                                // 端侧 ASR 开关 + 模型下载/删除
                                FlSettingRow(
                                    icon = Icons.Rounded.Mic,
                                    title = "优先端侧 ASR（SenseVoiceSmall）",
                                    subtitle = if (localVoice.asrReady) {
                                        "已下载（${LocalVoiceModelManager.formatByteSize(localVoice.asrSizeBytes)}）"
                                    } else {
                                        "未下载，开启后需先从服务端拉取模型包"
                                    },
                                    trailing = {
                                        Switch(
                                            checked = prefs.preferLocalAsr,
                                            onCheckedChange = actions.onToggleLocalAsr,
                                        )
                                    },
                                )
                                Row(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .padding(top = 4.dp),
                                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                                ) {
                                    if (!localVoice.asrReady) {
                                        OutlinedButton(
                                            onClick = actions.onDownloadAsrModel,
                                            enabled = !localVoice.isDownloading,
                                            modifier = Modifier.weight(1f),
                                        ) {
                                            Icon(
                                                imageVector = Icons.Rounded.Download,
                                                contentDescription = null,
                                                modifier = Modifier.size(16.dp),
                                            )
                                            Spacer(modifier = Modifier.width(6.dp))
                                            Text("下载 SenseVoice 模型")
                                        }
                                    } else {
                                        OutlinedButton(
                                            onClick = actions.onDeleteAsrModel,
                                            enabled = !localVoice.isDownloading,
                                            modifier = Modifier.weight(1f),
                                        ) {
                                            Icon(
                                                imageVector = Icons.Rounded.DeleteOutline,
                                                contentDescription = null,
                                                modifier = Modifier.size(16.dp),
                                            )
                                            Spacer(modifier = Modifier.width(6.dp))
                                            Text("移除离线 ASR 模型")
                                        }
                                    }
                                }

                                HorizontalDivider(
                                    modifier = Modifier.padding(vertical = 10.dp),
                                    color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.45f),
                                )

                                // 端侧 TTS 开关 + 私有 ONNX 音色包管理
                                FlSettingRow(
                                    icon = Icons.Rounded.RecordVoiceOver,
                                    title = "优先端侧 TTS（私有 ONNX 音色）",
                                    subtitle = "选用 edge-tts 或 GPT-SoVITS 时自动走云端",
                                    trailing = {
                                        Switch(
                                            checked = prefs.preferLocalTts,
                                            onCheckedChange = actions.onToggleLocalTts,
                                        )
                                    },
                                )

                                if (downloadableOnnxVoices.isNotEmpty()) {
                                    Spacer(modifier = Modifier.height(6.dp))
                                    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                                        downloadableOnnxVoices.forEach { voice ->
                                            val downloaded = voice.id in localVoice.downloadedVoiceIds
                                            val bytes = localVoice.voiceSizesBytes[voice.id] ?: 0L
                                            Surface(
                                                shape = RoundedCornerShape(12.dp),
                                                color = MaterialTheme.colorScheme.surfaceContainer,
                                                modifier = Modifier.fillMaxWidth(),
                                            ) {
                                                Row(
                                                    modifier = Modifier
                                                        .fillMaxWidth()
                                                        .padding(horizontal = 12.dp, vertical = 8.dp),
                                                    verticalAlignment = Alignment.CenterVertically,
                                                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                                                ) {
                                                    Column(modifier = Modifier.weight(1f)) {
                                                        Text(
                                                            text = voice.name,
                                                            style = MaterialTheme.typography.bodyMedium,
                                                            fontWeight = FontWeight.Medium,
                                                            maxLines = 1,
                                                            overflow = TextOverflow.Ellipsis,
                                                        )
                                                        Text(
                                                            text = if (downloaded) {
                                                                "已缓存本地 · ${LocalVoiceModelManager.formatByteSize(bytes)}"
                                                            } else {
                                                                "未下载到本地"
                                                            },
                                                            style = MaterialTheme.typography.labelSmall,
                                                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                                                        )
                                                    }
                                                    if (downloaded) {
                                                        IconButton(
                                                            onClick = { actions.onDeleteVoiceModel(voice.id) },
                                                            enabled = !localVoice.isDownloading,
                                                            modifier = Modifier.size(32.dp),
                                                        ) {
                                                            Icon(
                                                                imageVector = Icons.Rounded.DeleteOutline,
                                                                contentDescription = "删除本地音色缓存",
                                                                modifier = Modifier.size(18.dp),
                                                            )
                                                        }
                                                    } else {
                                                        IconButton(
                                                            onClick = { actions.onDownloadVoiceModel(voice.id, voice.name) },
                                                            enabled = !localVoice.isDownloading,
                                                            modifier = Modifier.size(32.dp),
                                                        ) {
                                                            Icon(
                                                                imageVector = Icons.Rounded.Download,
                                                                contentDescription = "下载到本地",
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

                                if (localVoice.totalSizeBytes > 0L) {
                                    Spacer(modifier = Modifier.height(10.dp))
                                    TextButton(
                                        onClick = actions.onClearLocalModels,
                                        enabled = !localVoice.isDownloading,
                                        modifier = Modifier.align(Alignment.End),
                                    ) {
                                        Text("清理全部本地模型缓存")
                                    }
                                }
                            }
                        }
                    }
                }

                SettingsSubPage.UPDATE -> {
                    LazyColumn(
                        modifier = Modifier.fillMaxSize(),
                        contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 12.dp, bottom = 36.dp),
                        verticalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        item {
                            FlTonalCard(modifier = Modifier.fillMaxWidth()) {
                                FlSettingRow(
                                    icon = Icons.Rounded.SystemUpdate,
                                    title = "当前版本 v${BuildConfig.VERSION_NAME} (Build #${BuildConfig.VERSION_CODE})",
                                    subtitle = "覆盖安装保留登录态",
                                )
                                HorizontalDivider(
                                    modifier = Modifier.padding(vertical = 8.dp),
                                    color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.45f),
                                )
                                FlSettingRow(
                                    icon = Icons.Rounded.Download,
                                    title = "收到新版本自动下载并安装",
                                    subtitle = "构建完成后自动下载并拉起系统安装",
                                    trailing = {
                                        Switch(
                                            checked = prefs.autoDownloadUpdates,
                                            onCheckedChange = actions.onToggleAutoDownloadUpdates,
                                        )
                                    },
                                )
                                Spacer(modifier = Modifier.height(8.dp))
                                UpdateStatusSection(
                                    updateState = updateState,
                                    onCheckUpdate = actions.onCheckUpdate,
                                    onDownloadUpdate = actions.onDownloadUpdate,
                                    onInstallUpdate = actions.onInstallUpdate,
                                )
                            }
                        }
                    }
                }
            }
        }
    }

    if (showLogoutDialog) {
        AlertDialog(
            onDismissRequest = { showLogoutDialog = false },
            title = { Text("退出登录", fontWeight = FontWeight.SemiBold) },
            text = { Text("确定要退出当前账号吗？退出后需要重新登录以同步对话与知识库。") },
            confirmButton = {
                TextButton(
                    onClick = {
                        showLogoutDialog = false
                        actions.onLogout()
                    },
                ) {
                    Text("退出登录", color = MaterialTheme.colorScheme.error, fontWeight = FontWeight.SemiBold)
                }
            },
            dismissButton = {
                TextButton(onClick = { showLogoutDialog = false }) {
                    Text("取消")
                }
            },
        )
    }

    if (activeSheet != VoicePickerSheet.NONE) {
        ModalBottomSheet(
            onDismissRequest = { activeSheet = VoicePickerSheet.NONE },
            containerColor = MaterialTheme.colorScheme.surfaceContainerLow,
        ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .navigationBarsPadding()
                    .padding(horizontal = 20.dp)
                    .padding(bottom = 20.dp),
            ) {
                val sheetTitle = when (activeSheet) {
                    VoicePickerSheet.ASR -> "选择语音识别模型"
                    VoicePickerSheet.SYSTEM_VOICE -> "选择系统播报音色"
                    VoicePickerSheet.CUSTOM_VOICE -> "选择我的专属音色"
                    VoicePickerSheet.NONE -> ""
                }
                var sheetQuery by remember(activeSheet) { mutableStateOf("") }
                val q = sheetQuery.trim().lowercase()
                val filteredAsr = remember(asrModels, q) {
                    if (q.isEmpty()) asrModels else asrModels.filter { it.label.lowercase().contains(q) || it.id.lowercase().contains(q) }
                }
                val filteredSystemVoices = remember(systemVoices, q) {
                    if (q.isEmpty()) systemVoices else systemVoices.filter { it.label.lowercase().contains(q) || it.id.lowercase().contains(q) }
                }
                val filteredCustomVoices = remember(allCustomVoices, q) {
                    if (q.isEmpty()) allCustomVoices else allCustomVoices.filter { it.name.lowercase().contains(q) || it.id.lowercase().contains(q) }
                }
                Text(
                    text = sheetTitle,
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.SemiBold,
                    modifier = Modifier.padding(bottom = 10.dp),
                )
                FlSheetSearchBar(
                    query = sheetQuery,
                    onQueryChange = { sheetQuery = it },
                    placeholder = "搜索选项名称",
                    modifier = Modifier.padding(bottom = 10.dp),
                )

                LazyColumn(
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(max = 360.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    when (activeSheet) {
                        VoicePickerSheet.ASR -> {
                            items(filteredAsr, key = { it.id }) { asr ->
                                PickerOptionCard(
                                    title = asr.label,
                                    subtitle = if (asr.isFree) "免费额度可用" else null,
                                    selected = prefs.selectedAsrId == asr.id,
                                    onClick = {
                                        actions.onSelectAsr(asr.id)
                                        activeSheet = VoicePickerSheet.NONE
                                    },
                                )
                            }
                        }

                        VoicePickerSheet.SYSTEM_VOICE -> {
                            items(filteredSystemVoices, key = { it.id }) { voice ->
                                val isLoading = preview.loadingVoiceId == voice.id
                                val isPlaying = preview.playingVoiceId == voice.id
                                PickerOptionCard(
                                    title = voice.label,
                                    subtitle = if (voice.isFree) "系统音色 · 免费" else "系统音色",
                                    selected = prefs.selectedVoiceIsSystem && prefs.selectedVoiceId == voice.id,
                                    onClick = {
                                        actions.onSelectVoice(voice.id, true)
                                        activeSheet = VoicePickerSheet.NONE
                                    },
                                    trailing = {
                                        VoicePreviewIconButton(
                                            isLoading = isLoading,
                                            isPlaying = isPlaying,
                                            onClick = {
                                                if (isLoading || isPlaying) actions.onStopPreview() else actions.onPreviewVoice(voice.id, true)
                                            },
                                        )
                                    },
                                )
                            }
                        }

                        VoicePickerSheet.CUSTOM_VOICE -> {
                            items(filteredCustomVoices, key = { it.id }) { voice ->
                                val ready = voice.status == "ready"
                                val isLoading = preview.loadingVoiceId == voice.id
                                val isPlaying = preview.playingVoiceId == voice.id
                                val statusText = when {
                                    ready -> if (voice.isLocal) "自有音色包" else "云端复刻音色"
                                    voice.status == "pending" -> "处理中，暂不可用"
                                    else -> "创建失败"
                                }
                                PickerOptionCard(
                                    title = voice.name,
                                    subtitle = statusText,
                                    selected = !prefs.selectedVoiceIsSystem && prefs.selectedVoiceId == voice.id,
                                    enabled = ready,
                                    onClick = {
                                        if (ready) {
                                            actions.onSelectVoice(voice.id, false)
                                            activeSheet = VoicePickerSheet.NONE
                                        }
                                    },
                                    trailing = if (ready) {
                                        {
                                            VoicePreviewIconButton(
                                                isLoading = isLoading,
                                                isPlaying = isPlaying,
                                                onClick = {
                                                    if (isLoading || isPlaying) actions.onStopPreview() else actions.onPreviewVoice(voice.id, false)
                                                },
                                            )
                                        }
                                    } else null,
                                )
                            }
                        }

                        VoicePickerSheet.NONE -> Unit
                    }
                }
            }
        }
    }
}

@Composable
private fun SettingsGroupSection(
    label: String,
    content: @Composable ColumnScope.() -> Unit,
) {
    Column(modifier = Modifier.fillMaxWidth()) {
        Text(
            text = label,
            style = MaterialTheme.typography.labelMedium,
            fontSize = 13.sp,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(start = 12.dp, bottom = 6.dp),
        )
        SettingsGroupCard(content = content)
    }
}

@Composable
private fun SettingsGroupCard(
    content: @Composable ColumnScope.() -> Unit,
) {
    Surface(
        shape = RoundedCornerShape(18.dp),
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        border = BorderStroke(0.6.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.45f)),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(modifier = Modifier.fillMaxWidth(), content = content)
    }
}

@Composable
private fun SettingsListRow(
    icon: ImageVector,
    title: String,
    trailingText: String? = null,
    tint: Color = MaterialTheme.colorScheme.onSurface,
    onClick: () -> Unit,
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clickable(onClick = onClick)
            .padding(horizontal = 16.dp, vertical = 15.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(
            imageVector = icon,
            contentDescription = null,
            tint = tint,
            modifier = Modifier.size(22.dp),
        )
        Spacer(modifier = Modifier.width(14.dp))
        Text(
            text = title,
            style = MaterialTheme.typography.bodyLarge,
            color = tint,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f),
        )
        if (!trailingText.isNullOrBlank()) {
            Spacer(modifier = Modifier.width(8.dp))
            Text(
                text = trailingText,
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        Spacer(modifier = Modifier.width(4.dp))
        Icon(
            imageVector = Icons.AutoMirrored.Rounded.KeyboardArrowRight,
            contentDescription = null,
            tint = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.65f),
            modifier = Modifier.size(20.dp),
        )
    }
}

@Composable
private fun SettingsRowDivider() {
    HorizontalDivider(
        thickness = 0.6.dp,
        color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.4f),
        modifier = Modifier.padding(start = 52.dp, end = 16.dp),
    )
}

@Composable
private fun UpdateStatusSection(
    updateState: UpdateState,
    onCheckUpdate: () -> Unit,
    onDownloadUpdate: (UpdateInfo) -> Unit,
    onInstallUpdate: (File) -> Unit,
) {
    when (updateState) {
        UpdateState.Idle -> {
            OutlinedButton(
                onClick = onCheckUpdate,
                shape = RoundedCornerShape(14.dp),
                modifier = Modifier.fillMaxWidth(),
            ) { Text("检查更新") }
        }

        UpdateState.Checking -> {
            LinearProgressIndicator(modifier = Modifier.fillMaxWidth())
            Spacer(modifier = Modifier.height(6.dp))
            Text("正在检查最新版本…", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }

        is UpdateState.UpToDate -> {
            Text(
                text = "当前已是最新版本（v${updateState.currentVersion}）",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.primary,
            )
            Spacer(modifier = Modifier.height(8.dp))
            OutlinedButton(
                onClick = onCheckUpdate,
                shape = RoundedCornerShape(14.dp),
                modifier = Modifier.fillMaxWidth(),
            ) { Text("重新检查") }
        }

        is UpdateState.Available -> {
            val sizeMb = "%.1f MB".format(updateState.info.apkSizeBytes / 1024f / 1024f)
            Text(
                text = "发现新版本：${updateState.info.title}（$sizeMb）",
                style = MaterialTheme.typography.bodyMedium,
                fontWeight = FontWeight.Medium,
                color = MaterialTheme.colorScheme.primary,
            )
            Spacer(modifier = Modifier.height(8.dp))
            Button(
                onClick = { onDownloadUpdate(updateState.info) },
                shape = RoundedCornerShape(14.dp),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text("下载并安装更新")
            }
        }

        is UpdateState.Downloading -> {
            val pct = (updateState.progress * 100).toInt()
            val dlMb = "%.1f".format(updateState.downloadedBytes / 1024f / 1024f)
            val totalMb = "%.1f".format(updateState.info.apkSizeBytes / 1024f / 1024f)
            LinearProgressIndicator(progress = { updateState.progress }, modifier = Modifier.fillMaxWidth())
            Spacer(modifier = Modifier.height(6.dp))
            Text(
                text = "正在下载 ${updateState.info.title}：$pct%（$dlMb / $totalMb MB）",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }

        is UpdateState.ReadyToInstall -> {
            Text(
                text = if (updateState.needsPermissionHint) {
                    "请在系统设置中允许「安装未知应用」，返回后点击下方按钮即可安装"
                } else {
                    "安装包已就绪：${updateState.info.title}"
                },
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.primary,
            )
            Spacer(modifier = Modifier.height(8.dp))
            Button(
                onClick = { onInstallUpdate(updateState.apkFile) },
                shape = RoundedCornerShape(14.dp),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text("立即安装")
            }
        }

        is UpdateState.Error -> {
            Text(text = updateState.message, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.error)
            Spacer(modifier = Modifier.height(8.dp))
            OutlinedButton(
                onClick = onCheckUpdate,
                shape = RoundedCornerShape(14.dp),
                modifier = Modifier.fillMaxWidth(),
            ) { Text("重试检查更新") }
        }
    }
}

@Composable
private fun PickerOptionCard(
    title: String,
    subtitle: String?,
    selected: Boolean,
    enabled: Boolean = true,
    onClick: () -> Unit,
    trailing: (@Composable () -> Unit)? = null,
) {
    Surface(
        shape = RoundedCornerShape(16.dp),
        color = if (selected) {
            MaterialTheme.colorScheme.primaryContainer.copy(alpha = 0.65f)
        } else {
            MaterialTheme.colorScheme.surfaceContainer
        },
        border = if (selected) BorderStroke(1.dp, MaterialTheme.colorScheme.primary.copy(alpha = 0.45f)) else null,
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(16.dp))
            .clickable(enabled = enabled, onClick = onClick),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 14.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = title,
                    style = MaterialTheme.typography.bodyMedium,
                    fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium,
                    color = if (enabled) MaterialTheme.colorScheme.onSurface else MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                if (!subtitle.isNullOrBlank()) {
                    Text(
                        text = subtitle,
                        style = MaterialTheme.typography.labelSmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            if (selected) {
                Icon(Icons.Rounded.Check, contentDescription = "已选中", tint = MaterialTheme.colorScheme.primary, modifier = Modifier.size(18.dp))
            }
            if (trailing != null) trailing()
        }
    }
}

@Composable
private fun VoicePreviewIconButton(
    isLoading: Boolean,
    isPlaying: Boolean,
    onClick: () -> Unit,
) {
    FilledTonalIconButton(onClick = onClick, modifier = Modifier.size(40.dp)) {
        when {
            isLoading -> CircularProgressIndicator(modifier = Modifier.size(16.dp), strokeWidth = 2.dp)
            isPlaying -> Icon(Icons.Rounded.Stop, contentDescription = "停止试听", tint = MaterialTheme.colorScheme.primary, modifier = Modifier.size(18.dp))
            else -> Icon(Icons.AutoMirrored.Rounded.VolumeUp, contentDescription = "试听音色", modifier = Modifier.size(18.dp))
        }
    }
}
