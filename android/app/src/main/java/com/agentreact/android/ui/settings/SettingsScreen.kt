package com.agentreact.android.ui.settings

import android.net.Uri
import android.provider.OpenableColumns
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.material.icons.automirrored.rounded.Article
import androidx.compose.material.icons.automirrored.rounded.HelpOutline
import androidx.compose.material.icons.rounded.Campaign
import androidx.compose.material.icons.rounded.Hub
import androidx.compose.material.icons.rounded.KeyboardArrowDown
import androidx.compose.material.icons.rounded.Language
import androidx.compose.material.icons.rounded.Memory
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.UploadFile
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.ui.platform.LocalContext
import com.agentreact.android.ui.theme.AppMonoTypography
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
import androidx.compose.runtime.mutableFloatStateOf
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
import com.agentreact.android.core.network.VoiceConfiguration
import com.agentreact.android.core.update.UpdateInfo
import com.agentreact.android.core.update.UpdateState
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
    MODELS("模型目录"),
    KNOWLEDGE("知识库管理"),
    APPEARANCE("外观"),
    VOICE("朗读音色"),
    UPDATE("检查更新"),
}

private enum class VoicePickerSheet {
    NONE,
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
)

data class SettingsActions(
    val onBack: () -> Unit,
    val onToggleKb: (String) -> Unit,
    val onRefreshAll: () -> Unit,
    val onSaveServerUrl: (String) -> Unit,
    val onLogout: () -> Unit,
    val onSelectVoice: (voiceId: String, isSystem: Boolean) -> Unit,
    val onPreviewVoice: (voiceId: String, isSystem: Boolean, customText: String?) -> Unit,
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

    val systemVoices = voiceConfig?.systemVoices.orEmpty()
    val allCustomVoices = voiceConfig?.voices.orEmpty()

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

    val themeModeShortLabel = when {
        prefs.themeMode == ThemeMode.DARK && prefs.amoledPureBlack -> "AMOLED"
        prefs.themeMode == ThemeMode.SYSTEM -> "跟随系统"
        prefs.themeMode == ThemeMode.LIGHT -> "浅色"
        else -> "深色"
    }
    val voiceSummaryLabel = remember(activeVoiceLabel, prefs.speechSpeed) {
        "$activeVoiceLabel · ${"%.1fx".format(prefs.speechSpeed)}"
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
                        verticalArrangement = Arrangement.spacedBy(16.dp),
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
                                    icon = Icons.Rounded.Hub,
                                    title = "模型目录",
                                    onClick = { activeSubPage = SettingsSubPage.MODELS },
                                )
                                SettingsRowDivider()
                                SettingsListRow(
                                    icon = Icons.AutoMirrored.Rounded.MenuBook,
                                    title = "知识库管理",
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
                                    icon = Icons.Rounded.Language,
                                    title = "语言",
                                    trailingText = "中文 (简体中文)",
                                    onClick = {},
                                )
                                SettingsRowDivider()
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
                                    title = "朗读音色",
                                    trailingText = voiceSummaryLabel,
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
                                    monoTrailing = true,
                                    onClick = { activeSubPage = SettingsSubPage.UPDATE },
                                )
                                SettingsRowDivider()
                                SettingsListRow(
                                    icon = Icons.AutoMirrored.Rounded.Article,
                                    title = "服务协议",
                                    onClick = {},
                                )
                            }
                        }

                        item {
                            SettingsGroupCard {
                                SettingsListRow(
                                    icon = Icons.AutoMirrored.Rounded.HelpOutline,
                                    title = "帮助与反馈",
                                    onClick = {},
                                )
                            }
                        }

                        item {
                            SettingsGroupCard {
                                SettingsListRow(
                                    icon = Icons.AutoMirrored.Rounded.Logout,
                                    title = "退出登录",
                                    showChevron = false,
                                    tint = MaterialTheme.colorScheme.onSurface,
                                    onClick = { showLogoutDialog = true },
                                )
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
                    val context = LocalContext.current
                    val defaultPreviewSentence = "你好，我是你的智能助手，现在正在为你播报这段自定义试听内容。"
                    var draftSpeechSpeed by remember(prefs.speechSpeed) {
                        mutableFloatStateOf(prefs.speechSpeed)
                    }
                    var sampleFileName by remember { mutableStateOf<String?>(null) }
                    var customModelFileName by remember { mutableStateOf<String?>(null) }
                    val cloneModels = remember { listOf("CosyVoice2-0.5B", "GPT-SoVITS v2", "Fish-Speech 1.5") }
                    var selectedCloneModel by remember { mutableStateOf(cloneModels.first()) }
                    var cloneModelMenuExpanded by remember { mutableStateOf(false) }
                    var cloneStatusText by remember { mutableStateOf<String?>(null) }
                    var customPreviewText by remember { mutableStateOf(defaultPreviewSentence) }

                    fun queryDisplayName(uri: Uri): String {
                        return runCatching {
                            context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { cursor ->
                                if (cursor.moveToFirst()) cursor.getString(0) else null
                            }
                        }.getOrNull() ?: uri.lastPathSegment.orEmpty().ifBlank { "已选文件" }
                    }

                    val samplePickerLauncher = rememberLauncherForActivityResult(
                        contract = ActivityResultContracts.OpenDocument(),
                    ) { uri ->
                        if (uri != null) {
                            sampleFileName = queryDisplayName(uri)
                            cloneStatusText = null
                        }
                    }
                    val customModelPickerLauncher = rememberLauncherForActivityResult(
                        contract = ActivityResultContracts.OpenDocument(),
                    ) { uri ->
                        if (uri != null) {
                            customModelFileName = queryDisplayName(uri)
                        }
                    }

                    val activeVoiceId = activeSystemVoice?.id ?: activeCustomVoice?.id
                    val activeIsSystem = activeSystemVoice != null
                    val activeLoading = activeVoiceId != null && preview.loadingVoiceId == activeVoiceId
                    val activePlaying = activeVoiceId != null && preview.playingVoiceId == activeVoiceId

                    LazyColumn(
                        modifier = Modifier.fillMaxSize(),
                        contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 36.dp),
                        verticalArrangement = Arrangement.spacedBy(16.dp),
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

                        // Card 1: 播报语速 + 播报音色 + 本地音色
                        item {
                            SettingsGroupCard {
                                Column(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .padding(16.dp),
                                    verticalArrangement = Arrangement.spacedBy(12.dp),
                                ) {
                                    // 1. 播报语速
                                    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                        Row(
                                            modifier = Modifier.fillMaxWidth(),
                                            verticalAlignment = Alignment.CenterVertically,
                                            horizontalArrangement = Arrangement.SpaceBetween,
                                        ) {
                                            Row(
                                                verticalAlignment = Alignment.CenterVertically,
                                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                                            ) {
                                                Icon(
                                                    imageVector = Icons.Rounded.Speed,
                                                    contentDescription = null,
                                                    tint = MaterialTheme.colorScheme.primary,
                                                    modifier = Modifier.size(20.dp),
                                                )
                                                Text(
                                                    text = "播报语速",
                                                    style = MaterialTheme.typography.titleMedium,
                                                    fontWeight = FontWeight.SemiBold,
                                                    color = MaterialTheme.colorScheme.onSurface,
                                                )
                                            }
                                            Surface(
                                                shape = CircleShape,
                                                color = MaterialTheme.colorScheme.secondaryContainer,
                                            ) {
                                                Text(
                                                    text = "${"%.1f".format(draftSpeechSpeed)}x",
                                                    style = AppMonoTypography.monoSmall,
                                                    color = MaterialTheme.colorScheme.primary,
                                                    modifier = Modifier.padding(horizontal = 8.dp, vertical = 2.dp),
                                                )
                                            }
                                        }

                                        Slider(
                                            value = draftSpeechSpeed,
                                            onValueChange = { draftSpeechSpeed = (it * 10f).toInt() / 10f },
                                            onValueChangeFinished = { actions.onSelectSpeed(draftSpeechSpeed) },
                                            valueRange = 0.8f..1.4f,
                                            steps = 5,
                                            modifier = Modifier.fillMaxWidth(),
                                        )

                                        val speedPresets = listOf(0.8f, 1.0f, 1.2f, 1.4f)
                                        Row(
                                            modifier = Modifier.fillMaxWidth(),
                                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                                        ) {
                                            speedPresets.forEach { preset ->
                                                val selected = kotlin.math.abs(draftSpeechSpeed - preset) < 0.05f
                                                Surface(
                                                    shape = CircleShape,
                                                    color = if (selected) {
                                                        MaterialTheme.colorScheme.secondaryContainer
                                                    } else {
                                                        MaterialTheme.colorScheme.surfaceContainerLow
                                                    },
                                                    border = BorderStroke(
                                                        1.dp,
                                                        if (selected) {
                                                            MaterialTheme.colorScheme.primary
                                                        } else {
                                                            MaterialTheme.colorScheme.outlineVariant
                                                        },
                                                    ),
                                                    modifier = Modifier
                                                        .weight(1f)
                                                        .height(32.dp)
                                                        .clip(CircleShape)
                                                        .clickable {
                                                            draftSpeechSpeed = preset
                                                            actions.onSelectSpeed(preset)
                                                        },
                                                ) {
                                                    Box(contentAlignment = Alignment.Center) {
                                                        Text(
                                                            text = "${"%.1f".format(preset)}x",
                                                            style = AppMonoTypography.monoSmall,
                                                            color = if (selected) {
                                                                MaterialTheme.colorScheme.primary
                                                            } else {
                                                                MaterialTheme.colorScheme.onSurfaceVariant
                                                            },
                                                        )
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    HorizontalDivider(
                                        color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f),
                                    )

                                    // 2. 播报音色
                                    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                        Row(
                                            verticalAlignment = Alignment.CenterVertically,
                                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                                        ) {
                                            Icon(
                                                imageVector = Icons.Rounded.RecordVoiceOver,
                                                contentDescription = null,
                                                tint = MaterialTheme.colorScheme.onSurface,
                                                modifier = Modifier.size(20.dp),
                                            )
                                            Text(
                                                text = "播报音色",
                                                style = MaterialTheme.typography.titleMedium,
                                                fontWeight = FontWeight.SemiBold,
                                                color = MaterialTheme.colorScheme.onSurface,
                                            )
                                        }
                                        Row(
                                            modifier = Modifier.fillMaxWidth(),
                                            verticalAlignment = Alignment.CenterVertically,
                                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                                        ) {
                                            FlPickerField(
                                                value = activeVoiceLabel,
                                                placeholder = "选择播报音色",
                                                badge = null,
                                                onClick = { activeSheet = VoicePickerSheet.SYSTEM_VOICE },
                                                modifier = Modifier.weight(1f),
                                            )
                                            VoicePreviewIconButton(
                                                isLoading = activeLoading,
                                                isPlaying = activePlaying,
                                                onClick = {
                                                    if (activeVoiceId != null) {
                                                        if (activeLoading || activePlaying) {
                                                            actions.onStopPreview()
                                                        } else {
                                                            actions.onPreviewVoice(activeVoiceId, activeIsSystem, null)
                                                        }
                                                    }
                                                },
                                            )
                                        }
                                    }

                                    HorizontalDivider(
                                        color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f),
                                    )

                                    // 3. 本地音色（上传样本 + 选择 TTS 模型复刻 + 上传自己的模型）
                                    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                                        Row(
                                            verticalAlignment = Alignment.CenterVertically,
                                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                                        ) {
                                            Icon(
                                                imageVector = Icons.Rounded.GraphicEq,
                                                contentDescription = null,
                                                tint = MaterialTheme.colorScheme.onSurface,
                                                modifier = Modifier.size(20.dp),
                                            )
                                            Text(
                                                text = "本地音色",
                                                style = MaterialTheme.typography.titleMedium,
                                                fontWeight = FontWeight.SemiBold,
                                                color = MaterialTheme.colorScheme.onSurface,
                                            )
                                        }

                                        DashedUploadBox(
                                            icon = Icons.Rounded.UploadFile,
                                            iconBg = MaterialTheme.colorScheme.secondaryContainer,
                                            iconTint = MaterialTheme.colorScheme.primary,
                                            title = sampleFileName ?: "上传音色样本",
                                            subtitle = if (sampleFileName != null) "已选择本地音频样本" else ".wav · .mp3 · .m4a (10–30s)",
                                            actionLabel = "选择音频",
                                            onClick = { samplePickerLauncher.launch(arrayOf("audio/*")) },
                                        )

                                        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                                            Text(
                                                text = "选择 TTS 模型复刻音色",
                                                style = MaterialTheme.typography.labelMedium,
                                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                            )
                                            Row(
                                                modifier = Modifier.fillMaxWidth(),
                                                verticalAlignment = Alignment.CenterVertically,
                                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                                            ) {
                                                Box(modifier = Modifier.weight(1f)) {
                                                    Surface(
                                                        shape = RoundedCornerShape(16.dp),
                                                        color = MaterialTheme.colorScheme.surfaceContainerLow,
                                                        border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant),
                                                        modifier = Modifier
                                                            .fillMaxWidth()
                                                            .height(40.dp)
                                                            .clip(RoundedCornerShape(16.dp))
                                                            .clickable { cloneModelMenuExpanded = true },
                                                    ) {
                                                        Row(
                                                            modifier = Modifier
                                                                .fillMaxSize()
                                                                .padding(horizontal = 12.dp),
                                                            verticalAlignment = Alignment.CenterVertically,
                                                            horizontalArrangement = Arrangement.SpaceBetween,
                                                        ) {
                                                            Text(
                                                                text = selectedCloneModel,
                                                                style = MaterialTheme.typography.bodyMedium,
                                                                color = MaterialTheme.colorScheme.onSurface,
                                                                maxLines = 1,
                                                                overflow = TextOverflow.Ellipsis,
                                                                modifier = Modifier.weight(1f),
                                                            )
                                                            Icon(
                                                                imageVector = Icons.Rounded.KeyboardArrowDown,
                                                                contentDescription = null,
                                                                tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                                                modifier = Modifier.size(18.dp),
                                                            )
                                                        }
                                                    }
                                                    DropdownMenu(
                                                        expanded = cloneModelMenuExpanded,
                                                        onDismissRequest = { cloneModelMenuExpanded = false },
                                                    ) {
                                                        cloneModels.forEach { model ->
                                                            DropdownMenuItem(
                                                                text = { Text(model, style = MaterialTheme.typography.bodyMedium) },
                                                                onClick = {
                                                                    selectedCloneModel = model
                                                                    cloneModelMenuExpanded = false
                                                                },
                                                            )
                                                        }
                                                    }
                                                }
                                                Surface(
                                                    shape = CircleShape,
                                                    color = MaterialTheme.colorScheme.secondaryContainer,
                                                    modifier = Modifier
                                                        .height(40.dp)
                                                        .clip(CircleShape)
                                                        .clickable {
                                                            cloneStatusText = if (sampleFileName == null) {
                                                                "请先选择本地音色样本音频"
                                                            } else {
                                                                "已准备使用 $selectedCloneModel 基于 $sampleFileName 复刻音色"
                                                            }
                                                        },
                                                ) {
                                                    Box(
                                                        modifier = Modifier.padding(horizontal = 14.dp),
                                                        contentAlignment = Alignment.Center,
                                                    ) {
                                                        Text(
                                                            text = "复刻音色",
                                                            style = MaterialTheme.typography.labelMedium,
                                                            color = MaterialTheme.colorScheme.primary,
                                                            fontWeight = FontWeight.SemiBold,
                                                        )
                                                    }
                                                }
                                            }
                                            if (!cloneStatusText.isNullOrBlank()) {
                                                Text(
                                                    text = cloneStatusText!!,
                                                    style = MaterialTheme.typography.labelSmall,
                                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                                )
                                            }
                                        }

                                        DashedUploadBox(
                                            icon = Icons.Rounded.Memory,
                                            iconBg = MaterialTheme.colorScheme.surfaceContainer,
                                            iconTint = MaterialTheme.colorScheme.onSurface,
                                            title = customModelFileName ?: "上传自己的模型",
                                            subtitle = if (customModelFileName != null) "已加载本地自定义模型" else ".pth · .ckpt · .onnx · .safetensors",
                                            actionLabel = "选择模型",
                                            onClick = { customModelPickerLauncher.launch(arrayOf("*/*")) },
                                        )
                                    }

                                    if (!preview.error.isNullOrBlank()) {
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
                        }

                        // Card 2: 自定义语句试听
                        item {
                            SettingsGroupCard {
                                Column(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .padding(16.dp),
                                    verticalArrangement = Arrangement.spacedBy(10.dp),
                                ) {
                                    Row(
                                        modifier = Modifier.fillMaxWidth(),
                                        verticalAlignment = Alignment.CenterVertically,
                                        horizontalArrangement = Arrangement.SpaceBetween,
                                    ) {
                                        Row(
                                            verticalAlignment = Alignment.CenterVertically,
                                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                                        ) {
                                            Icon(
                                                imageVector = Icons.Rounded.Campaign,
                                                contentDescription = null,
                                                tint = MaterialTheme.colorScheme.primary,
                                                modifier = Modifier.size(20.dp),
                                            )
                                            Text(
                                                text = "自定义语句试听",
                                                style = MaterialTheme.typography.titleMedium,
                                                fontWeight = FontWeight.SemiBold,
                                                color = MaterialTheme.colorScheme.onSurface,
                                            )
                                        }
                                        Text(
                                            text = "恢复默认",
                                            style = MaterialTheme.typography.labelSmall,
                                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                                            modifier = Modifier
                                                .clip(RoundedCornerShape(6.dp))
                                                .clickable { customPreviewText = defaultPreviewSentence }
                                                .padding(horizontal = 6.dp, vertical = 4.dp),
                                        )
                                    }

                                    OutlinedTextField(
                                        value = customPreviewText,
                                        onValueChange = { if (it.length <= 120) customPreviewText = it },
                                        minLines = 3,
                                        maxLines = 4,
                                        placeholder = { Text("输入想要试听的文本内容...") },
                                        shape = RoundedCornerShape(16.dp),
                                        colors = OutlinedTextFieldDefaults.colors(
                                            focusedContainerColor = MaterialTheme.colorScheme.surfaceContainerLow,
                                            unfocusedContainerColor = MaterialTheme.colorScheme.surfaceContainerLow,
                                            focusedBorderColor = MaterialTheme.colorScheme.primary,
                                            unfocusedBorderColor = MaterialTheme.colorScheme.outlineVariant,
                                        ),
                                        textStyle = MaterialTheme.typography.bodyMedium,
                                        modifier = Modifier.fillMaxWidth(),
                                    )

                                    Row(
                                        modifier = Modifier
                                            .fillMaxWidth()
                                            .padding(top = 2.dp),
                                        verticalAlignment = Alignment.CenterVertically,
                                        horizontalArrangement = Arrangement.SpaceBetween,
                                    ) {
                                        Text(
                                            text = if (activePlaying) {
                                                "正在以 ${"%.1f".format(draftSpeechSpeed)}x 语速试听..."
                                            } else if (activeLoading) {
                                                "正在合成试听音频..."
                                            } else {
                                                "当前：$activeVoiceLabel · ${"%.1f".format(draftSpeechSpeed)}x"
                                            },
                                            style = MaterialTheme.typography.labelSmall,
                                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                            modifier = Modifier
                                                .weight(1f)
                                                .padding(end = 8.dp),
                                        )
                                        Button(
                                            onClick = {
                                                if (activeVoiceId != null) {
                                                    if (activeLoading || activePlaying) {
                                                        actions.onStopPreview()
                                                    } else {
                                                        actions.onPreviewVoice(
                                                            activeVoiceId,
                                                            activeIsSystem,
                                                            customPreviewText.trim().ifBlank { null },
                                                        )
                                                    }
                                                }
                                            },
                                            shape = CircleShape,
                                            contentPadding = PaddingValues(horizontal = 16.dp, vertical = 8.dp),
                                            colors = ButtonDefaults.buttonColors(
                                                containerColor = MaterialTheme.colorScheme.primary,
                                                contentColor = MaterialTheme.colorScheme.onPrimary,
                                            ),
                                        ) {
                                            Icon(
                                                imageVector = if (activePlaying) Icons.Rounded.Stop else Icons.Rounded.PlayArrow,
                                                contentDescription = null,
                                                modifier = Modifier.size(18.dp),
                                            )
                                            Spacer(modifier = Modifier.width(4.dp))
                                            Text(
                                                text = if (activePlaying) "停止试听" else "试听语句",
                                                style = MaterialTheme.typography.labelMedium,
                                                fontWeight = FontWeight.SemiBold,
                                            )
                                        }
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
                    VoicePickerSheet.SYSTEM_VOICE -> "选择系统播报音色"
                    VoicePickerSheet.CUSTOM_VOICE -> "选择我的专属音色"
                    VoicePickerSheet.NONE -> ""
                }
                var sheetQuery by remember(activeSheet) { mutableStateOf("") }
                val q = sheetQuery.trim().lowercase()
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
                        VoicePickerSheet.SYSTEM_VOICE -> {
                            items(filteredSystemVoices, key = { "sys_${it.id}" }) { voice ->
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
                                                if (isLoading || isPlaying) actions.onStopPreview() else actions.onPreviewVoice(voice.id, true, null)
                                            },
                                        )
                                    },
                                )
                            }
                            items(filteredCustomVoices, key = { "custom_${it.id}" }) { voice ->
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
                                                    if (isLoading || isPlaying) actions.onStopPreview() else actions.onPreviewVoice(voice.id, false, null)
                                                },
                                            )
                                        }
                                    } else null,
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
                                                    if (isLoading || isPlaying) actions.onStopPreview() else actions.onPreviewVoice(voice.id, false, null)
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
