package com.agentreact.android.ui.settings

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.background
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
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.automirrored.rounded.VolumeUp
import androidx.compose.material.icons.rounded.AccountCircle
import androidx.compose.material.icons.rounded.Brightness6
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.Cloud
import androidx.compose.material.icons.rounded.ColorLens
import androidx.compose.material.icons.rounded.DarkMode
import androidx.compose.material.icons.rounded.Mic
import androidx.compose.material.icons.rounded.Palette
import androidx.compose.material.icons.rounded.RecordVoiceOver
import androidx.compose.material.icons.rounded.Speed
import androidx.compose.material.icons.rounded.Stop
import androidx.compose.material.icons.rounded.SystemUpdate
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledTonalIconButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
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
import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.ThemeMode
import com.agentreact.android.core.network.VoiceConfiguration
import com.agentreact.android.core.update.UpdateInfo
import com.agentreact.android.core.update.UpdateState
import com.agentreact.android.ui.theme.ACCENT_PALETTE_OPTIONS
import com.agentreact.android.ui.theme.FlExposedDropdown
import com.agentreact.android.ui.theme.FlSectionHeader
import com.agentreact.android.ui.theme.FlSettingRow
import com.agentreact.android.ui.theme.FlTonalCard
import java.io.File
import kotlin.math.abs

// 对齐 main 分支 frontend/src/features/conversations/voice/preferences.ts 的语速选项
private val VOICE_SPEED_OPTIONS = listOf(
    0.8f to "0.8×（较慢）",
    0.9f to "0.9×（舒缓）",
    1.0f to "1.0×（标准）",
    1.1f to "1.1×（轻快）",
    1.2f to "1.2×（较快）",
    1.4f to "1.4×（快速）",
)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SettingsScreen(
    prefs: AppPreferences,
    voiceConfig: VoiceConfiguration?,
    statusMessage: String?,
    previewLoadingVoiceId: String?,
    previewPlayingVoiceId: String?,
    previewError: String?,
    updateState: UpdateState,
    onBack: () -> Unit,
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
    onCheckUpdate: () -> Unit,
    onDownloadUpdate: (UpdateInfo) -> Unit,
    onInstallUpdate: (File) -> Unit,
) {
    var serverDraft by remember(prefs.serverUrl) { mutableStateOf(prefs.serverUrl) }
    var editingServer by remember { mutableStateOf(false) }

    var asrMenuExpanded by remember { mutableStateOf(false) }
    var speedMenuExpanded by remember { mutableStateOf(false) }
    var systemVoiceMenuExpanded by remember { mutableStateOf(false) }
    var customVoiceMenuExpanded by remember { mutableStateOf(false) }
    var themeMenuExpanded by remember { mutableStateOf(false) }
    var accentMenuExpanded by remember { mutableStateOf(false) }

    val asrModels = voiceConfig?.asrModels.orEmpty()
    val systemVoices = voiceConfig?.systemVoices.orEmpty()
    val allCustomVoices = voiceConfig?.voices.orEmpty()

    val activeAsrLabel = remember(prefs.selectedAsrId, asrModels) {
        val matched = asrModels.find { it.id == prefs.selectedAsrId }
        when {
            matched != null -> if (matched.isFree) "${matched.label} · 免费" else matched.label
            prefs.selectedAsrId.isNotBlank() -> prefs.selectedAsrId
            else -> ""
        }
    }
    val activeSpeedLabel = remember(prefs.speechSpeed) {
        VOICE_SPEED_OPTIONS.minByOrNull { abs(it.first - prefs.speechSpeed) }?.second
            ?: "${"%.1f".format(prefs.speechSpeed)}×"
    }
    val activeSystemVoice = remember(prefs.selectedVoiceId, prefs.selectedVoiceIsSystem, systemVoices) {
        if (prefs.selectedVoiceIsSystem) systemVoices.find { it.id == prefs.selectedVoiceId } else null
    }
    val activeCustomVoice = remember(prefs.selectedVoiceId, prefs.selectedVoiceIsSystem, allCustomVoices) {
        if (!prefs.selectedVoiceIsSystem) allCustomVoices.find { it.id == prefs.selectedVoiceId } else null
    }
    val activeAccentOption = remember(prefs.accentKey) {
        ACCENT_PALETTE_OPTIONS.find { it.key == prefs.accentKey } ?: ACCENT_PALETTE_OPTIONS.first()
    }
    val themeModeLabel = when (prefs.themeMode) {
        ThemeMode.SYSTEM -> "跟随系统"
        ThemeMode.LIGHT -> "浅色"
        ThemeMode.DARK -> "深色"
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
                        Icon(Icons.AutoMirrored.Rounded.ArrowBack, contentDescription = "返回对话")
                    }
                },
                title = {
                    Text(
                        text = "设置",
                        style = MaterialTheme.typography.titleMedium,
                        fontWeight = FontWeight.SemiBold,
                    )
                },
            )
        },
    ) { innerPadding ->
        LazyColumn(
            modifier = Modifier
                .fillMaxSize()
                .padding(innerPadding),
            contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 36.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            // 1. 账号与服务连接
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
                        title = "服务端地址",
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
                                label = { Text("后端 URL（含端口，如 :8444）") },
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

            // 2. 语音对话配置（对齐 main 分支 VoiceSettings + VoiceProfileList 的标准下拉交互）
            item { FlSectionHeader(title = "语音对话配置") }
            item {
                FlTonalCard(modifier = Modifier.fillMaxWidth()) {
                    // 2.1 语音识别模型（ASR）
                    FlSettingRow(
                        icon = Icons.Rounded.Mic,
                        title = "语音识别模型",
                        subtitle = "用于转写实时语音输入",
                    )
                    FlExposedDropdown(
                        value = activeAsrLabel,
                        placeholder = if (asrModels.isEmpty()) "尚未配置" else "请选择识别模型",
                        expanded = asrMenuExpanded,
                        onExpandedChange = { asrMenuExpanded = it },
                        enabled = asrModels.isNotEmpty(),
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        asrModels.forEach { asr ->
                            val selected = prefs.selectedAsrId == asr.id
                            DropdownMenuItem(
                                text = {
                                    Text(
                                        text = if (asr.isFree) "${asr.label} · 免费" else asr.label,
                                        fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                },
                                trailingIcon = if (selected) {
                                    {
                                        Icon(
                                            imageVector = Icons.Rounded.Check,
                                            contentDescription = null,
                                            tint = MaterialTheme.colorScheme.primary,
                                            modifier = Modifier.size(18.dp),
                                        )
                                    }
                                } else null,
                                onClick = {
                                    asrMenuExpanded = false
                                    onSelectAsr(asr.id)
                                },
                            )
                        }
                    }

                    HorizontalDivider(
                        modifier = Modifier.padding(vertical = 12.dp),
                        color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f),
                    )

                    // 2.2 播报语速（对齐 main 分支下拉选择）
                    FlSettingRow(
                        icon = Icons.Rounded.Speed,
                        title = "播报语速",
                        subtitle = "调整语音播报快慢",
                    )
                    FlExposedDropdown(
                        value = activeSpeedLabel,
                        placeholder = "选择播报语速",
                        expanded = speedMenuExpanded,
                        onExpandedChange = { speedMenuExpanded = it },
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        VOICE_SPEED_OPTIONS.forEach { (value, label) ->
                            val selected = abs(prefs.speechSpeed - value) < 0.05f
                            DropdownMenuItem(
                                text = {
                                    Text(
                                        text = label,
                                        fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
                                    )
                                },
                                trailingIcon = if (selected) {
                                    {
                                        Icon(
                                            imageVector = Icons.Rounded.Check,
                                            contentDescription = null,
                                            tint = MaterialTheme.colorScheme.primary,
                                            modifier = Modifier.size(18.dp),
                                        )
                                    }
                                } else null,
                                onClick = {
                                    speedMenuExpanded = false
                                    onSelectSpeed(value)
                                },
                            )
                        }
                    }

                    HorizontalDivider(
                        modifier = Modifier.padding(vertical = 12.dp),
                        color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f),
                    )

                    // 2.3 播报音色（对齐 main 分支：系统音色下拉 + 个人音色下拉，各自配试听按钮）
                    FlSettingRow(
                        icon = Icons.Rounded.RecordVoiceOver,
                        title = "播报音色",
                        subtitle = "选择助手朗读回复时使用的系统音色或个人音色",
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
                            FlExposedDropdown(
                                value = activeSystemVoice?.let {
                                    if (it.isFree) "${it.label} · 免费" else it.label
                                }.orEmpty(),
                                placeholder = "选择系统音色",
                                expanded = systemVoiceMenuExpanded,
                                onExpandedChange = { systemVoiceMenuExpanded = it },
                                modifier = Modifier.weight(1f),
                            ) {
                                systemVoices.forEach { voice ->
                                    val selected = prefs.selectedVoiceIsSystem && prefs.selectedVoiceId == voice.id
                                    DropdownMenuItem(
                                        text = {
                                            Text(
                                                text = if (voice.isFree) "${voice.label} · 免费" else voice.label,
                                                fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
                                                maxLines = 1,
                                                overflow = TextOverflow.Ellipsis,
                                            )
                                        },
                                        trailingIcon = if (selected) {
                                            {
                                                Icon(
                                                    imageVector = Icons.Rounded.Check,
                                                    contentDescription = null,
                                                    tint = MaterialTheme.colorScheme.primary,
                                                    modifier = Modifier.size(18.dp),
                                                )
                                            }
                                        } else null,
                                        onClick = {
                                            systemVoiceMenuExpanded = false
                                            onSelectVoice(voice.id, true)
                                        },
                                    )
                                }
                            }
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
                        Spacer(modifier = Modifier.height(10.dp))
                        val customId = activeCustomVoice?.id
                        val customReady = activeCustomVoice?.status == "ready"
                        val customLoading = customId != null && previewLoadingVoiceId == customId
                        val customPlaying = customId != null && previewPlayingVoiceId == customId
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            FlExposedDropdown(
                                value = activeCustomVoice?.name.orEmpty(),
                                placeholder = "选择个人音色（共 ${allCustomVoices.size} 个）",
                                expanded = customVoiceMenuExpanded,
                                onExpandedChange = { customVoiceMenuExpanded = it },
                                modifier = Modifier.weight(1f),
                            ) {
                                allCustomVoices.forEach { voice ->
                                    val ready = voice.status == "ready"
                                    val selected = !prefs.selectedVoiceIsSystem && prefs.selectedVoiceId == voice.id
                                    val statusSuffix = when {
                                        ready -> if (voice.isLocal) "自有音色包" else "云端复刻"
                                        voice.status == "pending" -> "处理中"
                                        else -> "创建失败"
                                    }
                                    DropdownMenuItem(
                                        enabled = ready,
                                        text = {
                                            Column {
                                                Text(
                                                    text = voice.name,
                                                    fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
                                                    maxLines = 1,
                                                    overflow = TextOverflow.Ellipsis,
                                                )
                                                Text(
                                                    text = statusSuffix,
                                                    style = MaterialTheme.typography.labelSmall,
                                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                                )
                                            }
                                        },
                                        trailingIcon = if (selected) {
                                            {
                                                Icon(
                                                    imageVector = Icons.Rounded.Check,
                                                    contentDescription = null,
                                                    tint = MaterialTheme.colorScheme.primary,
                                                    modifier = Modifier.size(18.dp),
                                                )
                                            }
                                        } else null,
                                        onClick = {
                                            customVoiceMenuExpanded = false
                                            if (ready) onSelectVoice(voice.id, false)
                                        },
                                    )
                                }
                            }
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

            // 3. 外观与主题
            item { FlSectionHeader(title = "外观与主题") }
            item {
                FlTonalCard(modifier = Modifier.fillMaxWidth()) {
                    FlSettingRow(
                        icon = Icons.Rounded.Brightness6,
                        title = "外观模式",
                        subtitle = "浅色、深色或跟随系统",
                    )
                    FlExposedDropdown(
                        value = themeModeLabel,
                        placeholder = "选择外观模式",
                        expanded = themeMenuExpanded,
                        onExpandedChange = { themeMenuExpanded = it },
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        listOf(
                            ThemeMode.SYSTEM to "跟随系统",
                            ThemeMode.LIGHT to "浅色",
                            ThemeMode.DARK to "深色",
                        ).forEach { (mode, label) ->
                            val selected = prefs.themeMode == mode
                            DropdownMenuItem(
                                text = {
                                    Text(
                                        text = label,
                                        fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
                                    )
                                },
                                trailingIcon = if (selected) {
                                    {
                                        Icon(
                                            imageVector = Icons.Rounded.Check,
                                            contentDescription = null,
                                            tint = MaterialTheme.colorScheme.primary,
                                            modifier = Modifier.size(18.dp),
                                        )
                                    }
                                } else null,
                                onClick = {
                                    themeMenuExpanded = false
                                    onSelectThemeMode(mode)
                                },
                            )
                        }
                    }

                    HorizontalDivider(
                        modifier = Modifier.padding(vertical = 10.dp),
                        color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f),
                    )

                    FlSettingRow(
                        icon = Icons.Rounded.ColorLens,
                        title = "跟随系统壁纸取色",
                        subtitle = "Android 12+ 自动采用 Material You 主题色",
                        trailing = {
                            Switch(
                                checked = prefs.dynamicColor,
                                onCheckedChange = onToggleDynamicColor,
                            )
                        },
                    )

                    if (!prefs.dynamicColor) {
                        FlSettingRow(
                            icon = Icons.Rounded.Palette,
                            title = "主题主色",
                            subtitle = "自定义应用配色方案",
                        )
                        FlExposedDropdown(
                            value = activeAccentOption.label,
                            placeholder = "选择主题主色",
                            expanded = accentMenuExpanded,
                            onExpandedChange = { accentMenuExpanded = it },
                            leadingDotColor = activeAccentOption.previewColor,
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            ACCENT_PALETTE_OPTIONS.forEach { option ->
                                val selected = prefs.accentKey == option.key
                                DropdownMenuItem(
                                    leadingIcon = {
                                        Box(
                                            modifier = Modifier
                                                .size(16.dp)
                                                .clip(CircleShape)
                                                .background(option.previewColor),
                                        )
                                    },
                                    text = {
                                        Text(
                                            text = option.label,
                                            fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
                                        )
                                    },
                                    trailingIcon = if (selected) {
                                        {
                                            Icon(
                                                imageVector = Icons.Rounded.Check,
                                                contentDescription = null,
                                                tint = MaterialTheme.colorScheme.primary,
                                                modifier = Modifier.size(18.dp),
                                            )
                                        }
                                    } else null,
                                    onClick = {
                                        accentMenuExpanded = false
                                        onSelectAccentKey(option.key)
                                    },
                                )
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
                }
            }

            // 4. 应用内更新
            item { FlSectionHeader(title = "应用更新") }
            item {
                FlTonalCard(modifier = Modifier.fillMaxWidth()) {
                    FlSettingRow(
                        icon = Icons.Rounded.SystemUpdate,
                        title = "当前版本 v${BuildConfig.VERSION_NAME} (Build #${BuildConfig.VERSION_CODE})",
                        subtitle = "覆盖安装保留登录态",
                    )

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

@Composable
private fun VoicePreviewIconButton(
    isLoading: Boolean,
    isPlaying: Boolean,
    onClick: () -> Unit,
) {
    FilledTonalIconButton(
        onClick = onClick,
        modifier = Modifier.size(48.dp),
    ) {
        when {
            isLoading -> CircularProgressIndicator(
                modifier = Modifier.size(18.dp),
                strokeWidth = 2.dp,
            )
            isPlaying -> Icon(
                imageVector = Icons.Rounded.Stop,
                contentDescription = "停止试听",
                tint = MaterialTheme.colorScheme.primary,
                modifier = Modifier.size(20.dp),
            )
            else -> Icon(
                imageVector = Icons.AutoMirrored.Rounded.VolumeUp,
                contentDescription = "试听音色",
                modifier = Modifier.size(20.dp),
            )
        }
    }
}
