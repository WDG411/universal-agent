package com.agentreact.android.ui.settings

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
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
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.automirrored.rounded.MenuBook
import androidx.compose.material.icons.automirrored.rounded.VolumeUp
import androidx.compose.material.icons.rounded.AccountCircle
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.Cloud
import androidx.compose.material.icons.rounded.ColorLens
import androidx.compose.material.icons.rounded.DarkMode
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.GraphicEq
import androidx.compose.material.icons.rounded.Mic
import androidx.compose.material.icons.rounded.RecordVoiceOver
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.Speed
import androidx.compose.material.icons.rounded.Stop
import androidx.compose.material.icons.rounded.SystemUpdate
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledTonalIconButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Slider
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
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
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentreact.android.BuildConfig
import com.agentreact.android.core.network.AgentApiClient
import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.KnowledgeBaseItem
import com.agentreact.android.core.network.ThemeMode
import com.agentreact.android.core.network.VoiceConfiguration
import com.agentreact.android.core.update.UpdateInfo
import com.agentreact.android.core.update.UpdateState
import com.agentreact.android.ui.models.ModelsScreen
import com.agentreact.android.ui.theme.ACCENT_PALETTE_OPTIONS
import com.agentreact.android.ui.theme.FlPickerField
import com.agentreact.android.ui.theme.FlSectionHeader
import com.agentreact.android.ui.theme.FlSettingRow
import com.agentreact.android.ui.theme.FlTonalCard
import java.io.File

private enum class GeneralSettingsTab(val label: String) {
    MODELS("模型控制台"),
    KNOWLEDGE("知识库"),
    VOICE("语音"),
    CLIENT("客户端"),
}

private enum class VoicePickerSheet {
    NONE,
    ASR,
    SYSTEM_VOICE,
    CUSTOM_VOICE,
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SettingsScreen(
    apiClient: AgentApiClient,
    prefs: AppPreferences,
    knowledgeBases: List<KnowledgeBaseItem>,
    voiceConfig: VoiceConfiguration?,
    statusMessage: String?,
    previewLoadingVoiceId: String?,
    previewPlayingVoiceId: String?,
    previewError: String?,
    updateState: UpdateState,
    onBack: () -> Unit,
    onToggleKb: (String) -> Unit,
    onRefreshAll: () -> Unit,
    onSaveServerUrl: (String) -> Unit,
    onLogout: () -> Unit,
    onSelectAsr: (asrId: String) -> Unit,
    onSelectVoice: (voiceId: String, isSystem: Boolean) -> Unit,
    onPreviewVoice: (voiceId: String, isSystem: Boolean) -> Unit,
    onStopPreview: () -> Unit,
    onSelectSpeed: (Float) -> Unit,
    onSelectThemeMode: (ThemeMode) -> Unit,
    onToggleDynamicColor: (Boolean) -> Unit,
    onToggleAmoledBlack: (Boolean) -> Unit,
    onSelectAccentKey: (String) -> Unit,
    onToggleAutoDownloadUpdates: (Boolean) -> Unit,
    onCheckUpdate: () -> Unit,
    onDownloadUpdate: (UpdateInfo) -> Unit,
    onInstallUpdate: (File) -> Unit,
) {
    var activeTab by remember { mutableStateOf(GeneralSettingsTab.MODELS) }
    var modelsRefreshTick by remember { mutableIntStateOf(0) }
    var serverDraft by remember(prefs.serverUrl) { mutableStateOf(prefs.serverUrl) }
    var editingServer by remember { mutableStateOf(false) }
    var activeSheet by remember { mutableStateOf(VoicePickerSheet.NONE) }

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
                        text = "通用",
                        style = MaterialTheme.typography.titleMedium,
                        fontWeight = FontWeight.SemiBold,
                    )
                },
                actions = {
                    if (activeTab == GeneralSettingsTab.MODELS || activeTab == GeneralSettingsTab.KNOWLEDGE) {
                        IconButton(
                            onClick = {
                                if (activeTab == GeneralSettingsTab.MODELS) {
                                    modelsRefreshTick += 1
                                }
                                onRefreshAll()
                            },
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
            // 对齐网页端 SettingsLayout.tsx：横向可滚动设置分区标签栏
            LazyRow(
                modifier = Modifier.fillMaxWidth(),
                contentPadding = PaddingValues(horizontal = 16.dp, vertical = 6.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                items(GeneralSettingsTab.entries, key = { it.name }) { tab ->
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
                                if (activeTab == GeneralSettingsTab.VOICE && tab != GeneralSettingsTab.VOICE) {
                                    onStopPreview()
                                }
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

            when (activeTab) {
                GeneralSettingsTab.MODELS -> {
                    ModelsScreen(
                        apiClient = apiClient,
                        onOpenDrawer = {},
                        onCatalogMutated = onRefreshAll,
                        embedded = true,
                        refreshTrigger = modelsRefreshTick,
                    )
                }

                GeneralSettingsTab.KNOWLEDGE -> {
                    Column(
                        modifier = Modifier
                            .fillMaxSize()
                            .padding(horizontal = 16.dp),
                    ) {
                        Spacer(modifier = Modifier.height(10.dp))
                        FlSectionHeader(
                            title = "知识库挂载管理",
                            subtitle = "已挂载 ${prefs.mountedKbIds.count { id -> knowledgeBases.any { it.kbId == id } }} / ${knowledgeBases.size} 个知识库",
                        )
                        Spacer(modifier = Modifier.height(8.dp))
                        if (knowledgeBases.isEmpty()) {
                            FlTonalCard(modifier = Modifier.fillMaxWidth()) {
                                Text("暂无可用知识库", style = MaterialTheme.typography.titleSmall)
                                Spacer(modifier = Modifier.height(4.dp))
                                Text(
                                    text = "同步你在服务端创建的知识库后，可在此一键开启检索挂载",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                        } else {
                            LazyVerticalGrid(
                                columns = GridCells.Adaptive(minSize = 156.dp),
                                contentPadding = PaddingValues(bottom = 32.dp),
                                horizontalArrangement = Arrangement.spacedBy(12.dp),
                                verticalArrangement = Arrangement.spacedBy(12.dp),
                            ) {
                                items(knowledgeBases, key = { it.kbId }) { kb ->
                                    val mounted = kb.kbId in prefs.mountedKbIds
                                    FlTonalCard(
                                        containerColor = if (mounted) {
                                            MaterialTheme.colorScheme.primaryContainer.copy(alpha = 0.55f)
                                        } else {
                                            MaterialTheme.colorScheme.surfaceContainerLow
                                        },
                                        onClick = { onToggleKb(kb.kbId) },
                                    ) {
                                        Row(
                                            modifier = Modifier.fillMaxWidth(),
                                            horizontalArrangement = Arrangement.SpaceBetween,
                                            verticalAlignment = Alignment.CenterVertically,
                                        ) {
                                            Icon(
                                                imageVector = Icons.AutoMirrored.Rounded.MenuBook,
                                                contentDescription = null,
                                                tint = MaterialTheme.colorScheme.primary,
                                            )
                                            Switch(
                                                checked = mounted,
                                                onCheckedChange = { onToggleKb(kb.kbId) },
                                            )
                                        }
                                        Spacer(modifier = Modifier.height(8.dp))
                                        Text(
                                            text = kb.name,
                                            style = MaterialTheme.typography.titleSmall,
                                            fontWeight = FontWeight.SemiBold,
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                        if (kb.description.isNotBlank()) {
                                            Spacer(modifier = Modifier.height(4.dp))
                                            Text(
                                                text = kb.description,
                                                style = MaterialTheme.typography.bodySmall,
                                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                                maxLines = 2,
                                                overflow = TextOverflow.Ellipsis,
                                            )
                                        }
                                        Spacer(modifier = Modifier.height(6.dp))
                                        Text(
                                            text = "${kb.readyDocCount}/${kb.documents.size} 份就绪文档",
                                            style = MaterialTheme.typography.labelSmall,
                                            color = MaterialTheme.colorScheme.primary,
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                    }
                                }
                            }
                        }
                    }
                }

                GeneralSettingsTab.VOICE -> {
                    LazyColumn(
                        modifier = Modifier.fillMaxSize(),
                        contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 12.dp, bottom = 36.dp),
                        verticalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        item { FlSectionHeader(title = "语音识别与播报") }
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
                                    color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f),
                                )

                                FlSettingRow(
                                    icon = Icons.Rounded.Speed,
                                    title = "播报语速",
                                    subtitle = "${"%.1f".format(prefs.speechSpeed)}x",
                                )
                                Slider(
                                    value = prefs.speechSpeed,
                                    onValueChange = onSelectSpeed,
                                    valueRange = 0.8f..1.4f,
                                    steps = 5,
                                )

                                HorizontalDivider(
                                    modifier = Modifier.padding(vertical = 10.dp),
                                    color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f),
                                )

                                FlSettingRow(
                                    icon = Icons.Rounded.RecordVoiceOver,
                                    title = "系统播报音色",
                                    subtitle = if (activeSystemVoice != null) "当前生效中" else "点击选择系统音色",
                                )
                                if (systemVoices.isNotEmpty()) {
                                    val sysId = activeSystemVoice?.id
                                    val sysLoading = sysId != null && previewLoadingVoiceId == sysId
                                    val sysPlaying = sysId != null && previewPlayingVoiceId == sysId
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
                                                    if (sysLoading || sysPlaying) onStopPreview() else onPreviewVoice(sysId, true)
                                                },
                                            )
                                        }
                                    }
                                }

                                if (allCustomVoices.isNotEmpty()) {
                                    HorizontalDivider(
                                        modifier = Modifier.padding(vertical = 12.dp),
                                        color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f),
                                    )
                                    val readyCount = allCustomVoices.count { it.status == "ready" }
                                    FlSettingRow(
                                        icon = Icons.Rounded.GraphicEq,
                                        title = "我的专属音色",
                                        subtitle = if (activeCustomVoice != null) "当前生效中" else "共 $readyCount 个就绪音色",
                                    )
                                    val customId = activeCustomVoice?.id
                                    val customReady = activeCustomVoice?.status == "ready"
                                    val customLoading = customId != null && previewLoadingVoiceId == customId
                                    val customPlaying = customId != null && previewPlayingVoiceId == customId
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
                                                    if (customLoading || customPlaying) onStopPreview() else onPreviewVoice(customId, false)
                                                },
                                            )
                                        }
                                    }
                                }

                                if (!previewError.isNullOrBlank()) {
                                    Spacer(modifier = Modifier.height(8.dp))
                                    Surface(
                                        shape = RoundedCornerShape(12.dp),
                                        color = MaterialTheme.colorScheme.errorContainer,
                                        modifier = Modifier.fillMaxWidth(),
                                    ) {
                                        Text(
                                            text = previewError,
                                            style = MaterialTheme.typography.bodySmall,
                                            color = MaterialTheme.colorScheme.onErrorContainer,
                                            modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
                                        )
                                    }
                                }
                            }
                        }
                    }
                }

                GeneralSettingsTab.CLIENT -> {
                    LazyColumn(
                        modifier = Modifier.fillMaxSize(),
                        contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 12.dp, bottom = 36.dp),
                        verticalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        item { FlSectionHeader(title = "账号与服务") }
                        item {
                            FlTonalCard(modifier = Modifier.fillMaxWidth()) {
                                FlSettingRow(
                                    icon = Icons.Rounded.AccountCircle,
                                    title = prefs.username.ifBlank { "已登录账号" },
                                    subtitle = "已连接，对话与知识库同步中",
                                    trailing = {
                                        OutlinedButton(onClick = onLogout) {
                                            Text("退出")
                                        }
                                    },
                                )
                                HorizontalDivider(
                                    modifier = Modifier.padding(vertical = 8.dp),
                                    color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f),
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
                                                onSaveServerUrl(serverDraft)
                                                editingServer = false
                                            },
                                            modifier = Modifier.fillMaxWidth(),
                                        ) {
                                            Text("保存服务端地址")
                                        }
                                    }
                                }
                                if (!statusMessage.isNullOrBlank()) {
                                    Spacer(modifier = Modifier.height(4.dp))
                                    Text(
                                        text = statusMessage,
                                        style = MaterialTheme.typography.bodySmall,
                                        color = MaterialTheme.colorScheme.primary,
                                    )
                                }
                            }
                        }

                        item { FlSectionHeader(title = "外观与主题") }
                        item {
                            FlTonalCard(modifier = Modifier.fillMaxWidth()) {
                                FlSettingRow(
                                    icon = Icons.Rounded.ColorLens,
                                    title = "跟随系统壁纸取色",
                                    subtitle = "Android 12+ 自动采用系统 Material You 主题色",
                                    trailing = {
                                        Switch(
                                            checked = prefs.dynamicColor,
                                            onCheckedChange = onToggleDynamicColor,
                                        )
                                    },
                                )

                                if (!prefs.dynamicColor) {
                                    Spacer(modifier = Modifier.height(4.dp))
                                    Row(
                                        modifier = Modifier
                                            .fillMaxWidth()
                                            .padding(horizontal = 4.dp, vertical = 4.dp),
                                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                                    ) {
                                        ACCENT_PALETTE_OPTIONS.forEach { option ->
                                            val picked = prefs.accentKey == option.key
                                            Surface(
                                                shape = RoundedCornerShape(14.dp),
                                                color = if (picked) {
                                                    MaterialTheme.colorScheme.primaryContainer
                                                } else {
                                                    MaterialTheme.colorScheme.surfaceContainer
                                                },
                                                modifier = Modifier
                                                    .weight(1f)
                                                    .clip(RoundedCornerShape(14.dp))
                                                    .clickable { onSelectAccentKey(option.key) },
                                            ) {
                                                Column(
                                                    modifier = Modifier.padding(vertical = 8.dp),
                                                    horizontalAlignment = Alignment.CenterHorizontally,
                                                    verticalArrangement = Arrangement.spacedBy(4.dp),
                                                ) {
                                                    Box(
                                                        modifier = Modifier
                                                            .size(22.dp)
                                                            .clip(CircleShape)
                                                            .background(option.previewColor),
                                                        contentAlignment = Alignment.Center,
                                                    ) {
                                                        if (picked) {
                                                            Icon(
                                                                imageVector = Icons.Rounded.Check,
                                                                contentDescription = null,
                                                                tint = MaterialTheme.colorScheme.onPrimary,
                                                                modifier = Modifier.size(14.dp),
                                                            )
                                                        }
                                                    }
                                                    Text(
                                                        text = option.label,
                                                        style = MaterialTheme.typography.labelSmall,
                                                        color = MaterialTheme.colorScheme.onSurface,
                                                    )
                                                }
                                            }
                                        }
                                    }
                                }

                                FlSettingRow(
                                    icon = Icons.Rounded.DarkMode,
                                    title = "纯黑 OLED 模式",
                                    subtitle = "深色模式下使用纯黑背景更省电",
                                    trailing = {
                                        Switch(
                                            checked = prefs.amoledPureBlack,
                                            onCheckedChange = onToggleAmoledBlack,
                                        )
                                    },
                                )
                                Spacer(modifier = Modifier.height(8.dp))
                                SingleChoiceSegmentedButtonRow(modifier = Modifier.fillMaxWidth()) {
                                    val themeOptions = listOf(
                                        ThemeMode.SYSTEM to "跟随系统",
                                        ThemeMode.LIGHT to "浅色",
                                        ThemeMode.DARK to "深色",
                                    )
                                    themeOptions.forEachIndexed { index, (mode, label) ->
                                        SegmentedButton(
                                            selected = prefs.themeMode == mode,
                                            onClick = { onSelectThemeMode(mode) },
                                            shape = SegmentedButtonDefaults.itemShape(index = index, count = themeOptions.size),
                                            label = { Text(label, maxLines = 1) },
                                        )
                                    }
                                }
                            }
                        }

                        item { FlSectionHeader(title = "应用更新") }
                        item {
                            FlTonalCard(modifier = Modifier.fillMaxWidth()) {
                                FlSettingRow(
                                    icon = Icons.Rounded.SystemUpdate,
                                    title = "当前版本 v${BuildConfig.VERSION_NAME} (Build #${BuildConfig.VERSION_CODE})",
                                    subtitle = "覆盖安装保留登录态",
                                )

                                HorizontalDivider(
                                    modifier = Modifier.padding(vertical = 8.dp),
                                    color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f),
                                )

                                FlSettingRow(
                                    icon = Icons.Rounded.Download,
                                    title = "收到新版本自动下载并安装",
                                    subtitle = "构建完成后自动下载并拉起系统安装",
                                    trailing = {
                                        Switch(
                                            checked = prefs.autoDownloadUpdates,
                                            onCheckedChange = onToggleAutoDownloadUpdates,
                                        )
                                    },
                                )

                                Spacer(modifier = Modifier.height(8.dp))

                                when (updateState) {
                                    UpdateState.Idle -> {
                                        OutlinedButton(
                                            onClick = onCheckUpdate,
                                            modifier = Modifier.fillMaxWidth(),
                                        ) {
                                            Text("检查更新")
                                        }
                                    }

                                    UpdateState.Checking -> {
                                        LinearProgressIndicator(modifier = Modifier.fillMaxWidth())
                                        Spacer(modifier = Modifier.height(6.dp))
                                        Text(
                                            text = "正在检查最新版本…",
                                            style = MaterialTheme.typography.bodySmall,
                                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                                        )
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
                                            modifier = Modifier.fillMaxWidth(),
                                        ) {
                                            Text("重新检查")
                                        }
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
                                            modifier = Modifier.fillMaxWidth(),
                                        ) {
                                            Text("下载并安装更新")
                                        }
                                    }

                                    is UpdateState.Downloading -> {
                                        val pct = (updateState.progress * 100).toInt()
                                        val dlMb = "%.1f".format(updateState.downloadedBytes / 1024f / 1024f)
                                        val totalMb = "%.1f".format(updateState.info.apkSizeBytes / 1024f / 1024f)
                                        LinearProgressIndicator(
                                            progress = { updateState.progress },
                                            modifier = Modifier.fillMaxWidth(),
                                        )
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
                                            modifier = Modifier.fillMaxWidth(),
                                        ) {
                                            Text("立即安装")
                                        }
                                    }

                                    is UpdateState.Error -> {
                                        Text(
                                            text = updateState.message,
                                            style = MaterialTheme.typography.bodySmall,
                                            color = MaterialTheme.colorScheme.error,
                                        )
                                        Spacer(modifier = Modifier.height(8.dp))
                                        OutlinedButton(
                                            onClick = onCheckUpdate,
                                            modifier = Modifier.fillMaxWidth(),
                                        ) {
                                            Text("重试检查更新")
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
                Text(
                    text = sheetTitle,
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.SemiBold,
                    modifier = Modifier.padding(bottom = 12.dp),
                )

                LazyColumn(
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(max = 380.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    when (activeSheet) {
                        VoicePickerSheet.ASR -> {
                            items(asrModels, key = { it.id }) { asr ->
                                val selected = prefs.selectedAsrId == asr.id
                                PickerOptionCard(
                                    title = asr.label,
                                    subtitle = if (asr.isFree) "免费额度可用" else null,
                                    selected = selected,
                                    onClick = {
                                        onSelectAsr(asr.id)
                                        activeSheet = VoicePickerSheet.NONE
                                    },
                                )
                            }
                        }

                        VoicePickerSheet.SYSTEM_VOICE -> {
                            items(systemVoices, key = { it.id }) { voice ->
                                val selected = prefs.selectedVoiceIsSystem && prefs.selectedVoiceId == voice.id
                                val isLoading = previewLoadingVoiceId == voice.id
                                val isPlaying = previewPlayingVoiceId == voice.id
                                PickerOptionCard(
                                    title = voice.label,
                                    subtitle = if (voice.isFree) "系统音色 · 免费" else "系统音色",
                                    selected = selected,
                                    onClick = {
                                        onSelectVoice(voice.id, true)
                                        activeSheet = VoicePickerSheet.NONE
                                    },
                                    trailing = {
                                        VoicePreviewIconButton(
                                            isLoading = isLoading,
                                            isPlaying = isPlaying,
                                            onClick = {
                                                if (isLoading || isPlaying) onStopPreview() else onPreviewVoice(voice.id, true)
                                            },
                                        )
                                    },
                                )
                            }
                        }

                        VoicePickerSheet.CUSTOM_VOICE -> {
                            items(allCustomVoices, key = { it.id }) { voice ->
                                val ready = voice.status == "ready"
                                val selected = !prefs.selectedVoiceIsSystem && prefs.selectedVoiceId == voice.id
                                val isLoading = previewLoadingVoiceId == voice.id
                                val isPlaying = previewPlayingVoiceId == voice.id
                                val statusText = when {
                                    ready -> if (voice.isLocal) "自有音色包" else "云端复刻音色"
                                    voice.status == "pending" -> "处理中，暂不可用"
                                    else -> "创建失败"
                                }
                                PickerOptionCard(
                                    title = voice.name,
                                    subtitle = statusText,
                                    selected = selected,
                                    enabled = ready,
                                    onClick = {
                                        if (ready) {
                                            onSelectVoice(voice.id, false)
                                            activeSheet = VoicePickerSheet.NONE
                                        }
                                    },
                                    trailing = if (ready) {
                                        {
                                            VoicePreviewIconButton(
                                                isLoading = isLoading,
                                                isPlaying = isPlaying,
                                                onClick = {
                                                    if (isLoading || isPlaying) onStopPreview() else onPreviewVoice(voice.id, false)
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
        border = if (selected) {
            BorderStroke(1.dp, MaterialTheme.colorScheme.primary.copy(alpha = 0.45f))
        } else {
            null
        },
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
                Icon(
                    imageVector = Icons.Rounded.Check,
                    contentDescription = "已选中",
                    tint = MaterialTheme.colorScheme.primary,
                    modifier = Modifier.size(18.dp),
                )
            }
            if (trailing != null) {
                trailing()
            }
        }
    }
}

@Composable
private fun VoicePreviewIconButton(
    isLoading: Boolean,
    isPlaying: Boolean,
    onClick: () -> Unit,
) {
    FilledTonalIconButton(
        onClick = onClick,
        modifier = Modifier.size(40.dp),
    ) {
        when {
            isLoading -> CircularProgressIndicator(
                modifier = Modifier.size(16.dp),
                strokeWidth = 2.dp,
            )
            isPlaying -> Icon(
                imageVector = Icons.Rounded.Stop,
                contentDescription = "停止试听",
                tint = MaterialTheme.colorScheme.primary,
                modifier = Modifier.size(18.dp),
            )
            else -> Icon(
                imageVector = Icons.AutoMirrored.Rounded.VolumeUp,
                contentDescription = "试听音色",
                modifier = Modifier.size(18.dp),
            )
        }
    }
}
