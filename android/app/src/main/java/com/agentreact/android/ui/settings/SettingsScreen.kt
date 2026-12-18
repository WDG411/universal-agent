package com.agentreact.android.ui.settings

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.Article
import androidx.compose.material.icons.automirrored.rounded.HelpOutline
import androidx.compose.material.icons.automirrored.rounded.KeyboardArrowLeft
import androidx.compose.material.icons.automirrored.rounded.Logout
import androidx.compose.material.icons.automirrored.rounded.MenuBook
import androidx.compose.material.icons.automirrored.rounded.VolumeUp
import androidx.compose.material.icons.rounded.AdminPanelSettings
import androidx.compose.material.icons.rounded.Hub
import androidx.compose.material.icons.rounded.Info
import androidx.compose.material.icons.rounded.Language
import androidx.compose.material.icons.rounded.LightMode
import androidx.compose.material.icons.rounded.PersonOutline
import androidx.compose.material.icons.rounded.PhoneForwarded
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material3.CenterAlignedTopAppBar
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledTonalIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.IconButtonDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.agentreact.android.BuildConfig
import com.agentreact.android.core.contacts.DeviceContactsRepository
import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.KnowledgeBaseItem
import com.agentreact.android.core.network.ModelMetaResponse
import com.agentreact.android.core.network.ThemeMode
import com.agentreact.android.core.network.UserInfo
import com.agentreact.android.core.network.VoiceConfiguration
import com.agentreact.android.core.network.VoiceProfile
import com.agentreact.android.core.update.UpdateInfo
import com.agentreact.android.core.update.UpdateState
import com.agentreact.android.data.repository.VoiceConfigRepository
import com.agentreact.android.ui.knowledge.KnowledgeScreen
import com.agentreact.android.ui.knowledge.KnowledgeViewModel
import com.agentreact.android.ui.models.ModelsScreen
import com.agentreact.android.ui.models.ModelsViewModel
import com.agentreact.android.voice.PstnCallCoordinator
import java.io.File

internal enum class SettingsSubPage(val title: String) {
    HOME("设置"),
    PROFILE("个人信息"),
    MODELS("模型目录"),
    KNOWLEDGE("知识库管理"),
    APPEARANCE("外观"),
    VOICE("朗读音色"),
    PSTN("代打电话管理"),
    UPDATE("检查更新"),
}

internal enum class VoicePickerSheet {
    NONE,
    SYSTEM_VOICE,
    CUSTOM_VOICE,
}

private enum class SettingsHomeDialog {
    NONE,
    LANGUAGE,
    TERMS,
    HELP_FEEDBACK,
    LOGOUT,
}

data class SettingsUiState(
    val prefs: AppPreferences,
    val currentUser: UserInfo? = null,
    val profileBusy: Boolean = false,
    val profileError: String? = null,
    val knowledgeEnabled: Boolean = true,
    val knowledgeBases: List<KnowledgeBaseItem>,
    val modelCatalog: ModelMetaResponse? = null,
    val voiceConfig: VoiceConfiguration?,
    val selectedVoiceUnavailableReason: String? = null,
    val statusMessage: String?,
    val preview: VoicePreviewUiState,
    val updateState: UpdateState,
    val canAccessConsole: Boolean = false,
)

data class SettingsActions(
    val onBack: () -> Unit,
    val onRefreshAll: () -> Unit,
    val onEnsureCurrentUserLoaded: () -> Unit = {},
    val onRefreshCurrentUser: () -> Unit = onEnsureCurrentUserLoaded,
    val onRefreshVoiceConfig: () -> Unit = onRefreshAll,
    val onUpdateProfile: (displayName: String, onSuccess: () -> Unit) -> Unit = { _, _ -> },
    val onChangePassword: (oldPassword: String, newPassword: String, onSuccess: () -> Unit) -> Unit = { _, _, _ -> },
    val onClearStatusMessage: () -> Unit = {},
    val onClearProfileError: () -> Unit = {},
    val onLogout: () -> Unit,
    val onSelectVoice: (voiceId: String, isSystem: Boolean) -> Unit,
    val onPreviewVoice: (voiceId: String, isSystem: Boolean, customText: String?) -> Unit,
    val onStopPreview: () -> Unit,
    val onClearPreviewError: () -> Unit = {},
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
    val onEnrollVoice: (
        name: String,
        refText: String,
        fileName: String,
        mimeType: String,
        bytes: ByteArray,
        onSuccess: (createdVoiceId: String) -> Unit,
        onError: (String) -> Unit,
    ) -> Unit = { _, _, _, _, _, _, _ -> },
    val onDeleteVoice: (
        voiceId: String,
        onSuccess: () -> Unit,
        onError: (String) -> Unit,
    ) -> Unit = { _, _, _ -> },
)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SettingsScreen(
    uiState: SettingsUiState,
    actions: SettingsActions,
    modelsViewModel: ModelsViewModel,
    knowledgeViewModel: KnowledgeViewModel,
    pstnCoordinator: PstnCallCoordinator,
    contactsRepository: DeviceContactsRepository,
) {
    val prefs = uiState.prefs
    val voiceConfig = uiState.voiceConfig
    val preview = uiState.preview
    val updateState = uiState.updateState

    var activeSubPage by remember { mutableStateOf(SettingsSubPage.HOME) }
    var modelsRefreshTick by remember { mutableIntStateOf(0) }
    var activeSheet by remember { mutableStateOf(VoicePickerSheet.NONE) }
    var activeDialog by remember { mutableStateOf(SettingsHomeDialog.NONE) }

    val systemVoices = voiceConfig?.systemVoices.orEmpty()
    val allCustomVoices = voiceConfig?.voices.orEmpty()

    val activeSystemVoice = remember(prefs.selectedVoiceId, prefs.selectedVoiceIsSystem, systemVoices) {
        if (prefs.selectedVoiceIsSystem) systemVoices.find { it.id == prefs.selectedVoiceId } else null
    }
    val activeCustomVoice = remember(prefs.selectedVoiceId, prefs.selectedVoiceIsSystem, allCustomVoices) {
        if (!prefs.selectedVoiceIsSystem) allCustomVoices.find { it.id == prefs.selectedVoiceId } else null
    }

    val voiceUnavailableReason = remember(
        uiState.selectedVoiceUnavailableReason,
        voiceConfig,
        prefs.selectedVoiceId,
        prefs.selectedVoiceIsSystem,
    ) {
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

    val navigateToSubPage: (SettingsSubPage) -> Unit = { target ->
        if (activeSubPage == SettingsSubPage.VOICE && target != SettingsSubPage.VOICE) {
            actions.onStopPreview()
        }
        activeSubPage = target
    }

    val leaveSubPage = {
        navigateToSubPage(SettingsSubPage.HOME)
    }

    BackHandler(enabled = activeSubPage != SettingsSubPage.HOME) {
        leaveSubPage()
    }

    // Entering Settings home ensures currentUser (and admin console entry) is hydrated if missing;
    // entering the Voice sub-page refreshes voice list so newly switched TTS engines appear immediately.
    LaunchedEffect(activeSubPage) {
        when (activeSubPage) {
            SettingsSubPage.HOME -> actions.onEnsureCurrentUserLoaded()
            SettingsSubPage.PROFILE -> actions.onRefreshCurrentUser()
            SettingsSubPage.VOICE -> actions.onRefreshVoiceConfig()
            SettingsSubPage.PSTN -> pstnCoordinator.refreshAssets()
            else -> Unit
        }
    }

    LaunchedEffect(uiState.knowledgeEnabled) {
        if (!uiState.knowledgeEnabled && activeSubPage == SettingsSubPage.KNOWLEDGE) {
            activeSubPage = SettingsSubPage.HOME
        }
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
                    if (
                        activeSubPage == SettingsSubPage.PROFILE ||
                        activeSubPage == SettingsSubPage.MODELS ||
                        activeSubPage == SettingsSubPage.KNOWLEDGE ||
                        activeSubPage == SettingsSubPage.VOICE ||
                        activeSubPage == SettingsSubPage.PSTN
                    ) {
                        IconButton(
                            onClick = {
                                when (activeSubPage) {
                                    SettingsSubPage.PROFILE -> actions.onRefreshCurrentUser()
                                    SettingsSubPage.MODELS -> {
                                        modelsRefreshTick += 1
                                        actions.onRefreshAll()
                                    }
                                    SettingsSubPage.VOICE -> actions.onRefreshVoiceConfig()
                                    SettingsSubPage.PSTN -> pstnCoordinator.refreshAssets()
                                    else -> actions.onRefreshAll()
                                }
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
                SettingsSubPage.HOME -> SettingsHomeSubPage(
                    username = uiState.currentUser?.username?.ifBlank { prefs.username } ?: prefs.username,
                    knowledgeEnabled = uiState.knowledgeEnabled,
                    canAccessConsole = uiState.canAccessConsole,
                    themeModeShortLabel = themeModeShortLabel,
                    voiceSummaryLabel = voiceSummaryLabel,
                    onOpenSubPage = navigateToSubPage,
                    onOpenConsole = actions.onOpenConsole,
                    onOpenLanguageDialog = { activeDialog = SettingsHomeDialog.LANGUAGE },
                    onOpenTermsDialog = { activeDialog = SettingsHomeDialog.TERMS },
                    onOpenHelpDialog = { activeDialog = SettingsHomeDialog.HELP_FEEDBACK },
                    onOpenLogoutDialog = { activeDialog = SettingsHomeDialog.LOGOUT },
                )

                SettingsSubPage.PROFILE -> SettingsProfileSubPage(
                    prefs = prefs,
                    currentUser = uiState.currentUser,
                    busy = uiState.profileBusy,
                    statusMessage = uiState.statusMessage,
                    errorMessage = uiState.profileError,
                    onClearStatusMessage = actions.onClearStatusMessage,
                    onClearErrorMessage = actions.onClearProfileError,
                    onUpdateProfile = actions.onUpdateProfile,
                    onChangePassword = actions.onChangePassword,
                    onOpenLogoutDialog = { activeDialog = SettingsHomeDialog.LOGOUT },
                )

                SettingsSubPage.MODELS -> ModelsScreen(
                    viewModel = modelsViewModel,
                    onOpenDrawer = {},
                    embedded = true,
                    refreshTrigger = modelsRefreshTick,
                    knowledgeEnabled = uiState.knowledgeEnabled,
                )

                SettingsSubPage.KNOWLEDGE -> KnowledgeScreen(
                    viewModel = knowledgeViewModel,
                    knowledgeBases = uiState.knowledgeBases,
                    modelCatalog = uiState.modelCatalog,
                    embedded = true,
                )

                SettingsSubPage.APPEARANCE -> SettingsAppearanceSubPage(
                    prefs = prefs,
                    onToggleDynamicColor = actions.onToggleDynamicColor,
                    onSelectAccentKey = actions.onSelectAccentKey,
                    onToggleAmoledBlack = actions.onToggleAmoledBlack,
                    onSelectThemeMode = actions.onSelectThemeMode,
                )

                SettingsSubPage.VOICE -> SettingsVoiceSubPage(
                    prefs = prefs,
                    preview = preview,
                    activeSystemVoice = activeSystemVoice,
                    activeCustomVoice = activeCustomVoice,
                    customVoices = allCustomVoices,
                    activeVoiceLabel = activeVoiceLabel,
                    voiceUnavailableReason = voiceUnavailableReason,
                    onRefreshAll = actions.onRefreshAll,
                    onSelectSpeed = actions.onSelectSpeed,
                    onSelectVoice = actions.onSelectVoice,
                    onOpenVoicePicker = { activeSheet = VoicePickerSheet.SYSTEM_VOICE },
                    onPreviewVoice = actions.onPreviewVoice,
                    onStopPreview = actions.onStopPreview,
                    onClearPreviewError = actions.onClearPreviewError,
                    onEnrollVoice = actions.onEnrollVoice,
                    onDeleteVoice = actions.onDeleteVoice,
                )

                SettingsSubPage.PSTN -> SettingsPstnSubPage(
                    pstnCoordinator = pstnCoordinator,
                    contactsRepository = contactsRepository,
                )

                SettingsSubPage.UPDATE -> SettingsUpdateSubPage(
                    autoDownloadUpdates = prefs.autoDownloadUpdates,
                    updateState = updateState,
                    onToggleAutoDownloadUpdates = actions.onToggleAutoDownloadUpdates,
                    onCheckUpdate = actions.onCheckUpdate,
                    onDownloadUpdate = actions.onDownloadUpdate,
                    onInstallUpdate = actions.onInstallUpdate,
                )
            }
        }
    }

    when (activeDialog) {
        SettingsHomeDialog.LANGUAGE -> SettingsLanguageDialog(
            onDismiss = { activeDialog = SettingsHomeDialog.NONE },
        )

        SettingsHomeDialog.TERMS -> SettingsTermsDialog(
            knowledgeEnabled = uiState.knowledgeEnabled,
            onDismiss = { activeDialog = SettingsHomeDialog.NONE },
        )

        SettingsHomeDialog.HELP_FEEDBACK -> SettingsHelpFeedbackDialog(
            username = uiState.currentUser?.username?.ifBlank { prefs.username } ?: prefs.username,
            onDismiss = { activeDialog = SettingsHomeDialog.NONE },
            onCheckUpdate = {
                activeDialog = SettingsHomeDialog.NONE
                navigateToSubPage(SettingsSubPage.UPDATE)
            },
        )

        SettingsHomeDialog.LOGOUT -> SettingsLogoutDialog(
            knowledgeEnabled = uiState.knowledgeEnabled,
            onDismiss = { activeDialog = SettingsHomeDialog.NONE },
            onConfirmLogout = {
                activeDialog = SettingsHomeDialog.NONE
                actions.onLogout()
            },
        )

        SettingsHomeDialog.NONE -> Unit
    }

    if (activeSheet != VoicePickerSheet.NONE) {
        VoicePickerModalSheet(
            activeSheet = activeSheet,
            prefs = prefs,
            systemVoices = systemVoices,
            customVoices = allCustomVoices,
            preview = preview,
            onDismiss = { activeSheet = VoicePickerSheet.NONE },
            onSelectVoice = { voiceId, isSystem ->
                actions.onSelectVoice(voiceId, isSystem)
                activeSheet = VoicePickerSheet.NONE
            },
            onPreviewVoice = actions.onPreviewVoice,
            onStopPreview = actions.onStopPreview,
        )
    }
}

@Composable
private fun SettingsHomeSubPage(
    username: String,
    knowledgeEnabled: Boolean,
    canAccessConsole: Boolean,
    themeModeShortLabel: String,
    voiceSummaryLabel: String,
    onOpenSubPage: (SettingsSubPage) -> Unit,
    onOpenConsole: () -> Unit,
    onOpenLanguageDialog: () -> Unit,
    onOpenTermsDialog: () -> Unit,
    onOpenHelpDialog: () -> Unit,
    onOpenLogoutDialog: () -> Unit,
) {
    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 36.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        item {
            SettingsGroupSection(label = "账户") {
                SettingsListRow(
                    icon = Icons.Rounded.PersonOutline,
                    title = "个人信息",
                    trailingText = username.ifBlank { "已登录" },
                    onClick = { onOpenSubPage(SettingsSubPage.PROFILE) },
                )
                SettingsRowDivider()
                SettingsListRow(
                    icon = Icons.Rounded.Hub,
                    title = "模型目录",
                    onClick = { onOpenSubPage(SettingsSubPage.MODELS) },
                )
                if (knowledgeEnabled) {
                    SettingsRowDivider()
                    SettingsListRow(
                        icon = Icons.AutoMirrored.Rounded.MenuBook,
                        title = "知识库管理",
                        onClick = { onOpenSubPage(SettingsSubPage.KNOWLEDGE) },
                    )
                }
                if (canAccessConsole) {
                    SettingsRowDivider()
                    SettingsListRow(
                        icon = Icons.Rounded.AdminPanelSettings,
                        title = "系统控制台",
                        onClick = onOpenConsole,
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
                    onClick = onOpenLanguageDialog,
                )
                SettingsRowDivider()
                SettingsListRow(
                    icon = Icons.Rounded.LightMode,
                    title = "外观",
                    trailingText = themeModeShortLabel,
                    onClick = { onOpenSubPage(SettingsSubPage.APPEARANCE) },
                )
            }
        }

        item {
            SettingsGroupSection(label = "语音") {
                SettingsListRow(
                    icon = Icons.AutoMirrored.Rounded.VolumeUp,
                    title = "朗读音色",
                    trailingText = voiceSummaryLabel,
                    onClick = { onOpenSubPage(SettingsSubPage.VOICE) },
                )
                SettingsRowDivider()
                SettingsListRow(
                    icon = Icons.Rounded.PhoneForwarded,
                    title = "代打电话管理",
                    trailingText = "分身 / 通讯录 / 模板",
                    onClick = { onOpenSubPage(SettingsSubPage.PSTN) },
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
                    onClick = { onOpenSubPage(SettingsSubPage.UPDATE) },
                )
                SettingsRowDivider()
                SettingsListRow(
                    icon = Icons.AutoMirrored.Rounded.Article,
                    title = "服务协议",
                    onClick = onOpenTermsDialog,
                )
            }
        }

        item {
            SettingsGroupCard {
                SettingsListRow(
                    icon = Icons.AutoMirrored.Rounded.HelpOutline,
                    title = "帮助与反馈",
                    onClick = onOpenHelpDialog,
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
                    onClick = onOpenLogoutDialog,
                )
            }
        }
    }
}
