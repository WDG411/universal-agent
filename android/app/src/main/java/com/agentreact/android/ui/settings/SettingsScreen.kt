package com.agentreact.android.ui.settings

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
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
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.automirrored.rounded.VolumeUp
import androidx.compose.material.icons.rounded.AccountCircle
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.Cloud
import androidx.compose.material.icons.rounded.ColorLens
import androidx.compose.material.icons.rounded.DarkMode
import androidx.compose.material.icons.rounded.GraphicEq
import androidx.compose.material.icons.rounded.Mic
import androidx.compose.material.icons.rounded.RecordVoiceOver
import androidx.compose.material.icons.rounded.Speed
import androidx.compose.material.icons.rounded.Stop
import androidx.compose.material.icons.rounded.SystemUpdate
import androidx.compose.material.icons.rounded.WifiTethering
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Slider
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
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
import com.agentreact.android.core.network.TransportMode
import com.agentreact.android.core.network.VoiceConfiguration
import com.agentreact.android.core.update.UpdateInfo
import com.agentreact.android.core.update.UpdateState
import com.agentreact.android.ui.theme.ACCENT_PALETTE_OPTIONS
import com.agentreact.android.ui.theme.FlSectionHeader
import com.agentreact.android.ui.theme.FlSettingRow
import com.agentreact.android.ui.theme.FlTonalCard
import java.io.File

@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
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
    onSelectTransport: (TransportMode) -> Unit,
    onSelectThemeMode: (ThemeMode) -> Unit,
    onToggleDynamicColor: (Boolean) -> Unit,
    onToggleAmoledBlack: (Boolean) -> Unit,
    onSelectAccentKey: (String) -> Unit,
    onCheckUpdate: () -> Unit,
    onDownloadUpdate: (UpdateInfo) -> Unit,
    onInstallUpdate: (File) -> Unit,
) {
    var serverDraft by remember(prefs.serverUrl) { mutableStateOf(prefs.serverUrl) }
    val activeAsrLabel = remember(prefs.selectedAsrId, voiceConfig) {
        voiceConfig?.asrModels?.find { it.id == prefs.selectedAsrId }?.label ?: prefs.selectedAsrId
    }
    val activeVoiceLabel = remember(prefs.selectedVoiceId, prefs.selectedVoiceIsSystem, voiceConfig) {
        if (prefs.selectedVoiceIsSystem) {
            voiceConfig?.systemVoices?.find { it.id == prefs.selectedVoiceId }?.label ?: prefs.selectedVoiceId
        } else {
            voiceConfig?.voices?.find { it.id == prefs.selectedVoiceId }?.name ?: prefs.selectedVoiceId
        }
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
                        subtitle = "已连接，对话历史、知识库与语音同步中",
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
                    )
                    OutlinedTextField(
                        value = serverDraft,
                        onValueChange = { serverDraft = it },
                        singleLine = true,
                        shape = RoundedCornerShape(14.dp),
                        label = { Text("后端 URL（含端口，如 :8444）") },
                        modifier = Modifier.fillMaxWidth(),
                    )
                    Spacer(modifier = Modifier.height(8.dp))
                    OutlinedButton(
                        onClick = { onSaveServerUrl(serverDraft) },
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Text("保存服务端地址")
                    }
                    if (!statusMessage.isNullOrBlank()) {
                        Spacer(modifier = Modifier.height(6.dp))
                        Text(
                            text = statusMessage,
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.primary,
                        )
                    }
                }
            }

            // 2. 实时语音与传输通道
            item { FlSectionHeader(title = "语音与传输") }
            item {
                FlTonalCard(modifier = Modifier.fillMaxWidth()) {
                    FlSettingRow(
                        icon = Icons.Rounded.WifiTethering,
                        title = "语音传输协议",
                        subtitle = when (prefs.transportMode) {
                            TransportMode.WS -> "全双工二进制 WebSocket（边说边传、首句快切、毫秒打断）"
                            TransportMode.SSE -> "HTTP/2 单连接 SSE（兼容模式）"
                            TransportMode.WEBRTC -> "WebRTC / LiveKit（二期规划）"
                        },
                    )
                    SingleChoiceSegmentedButtonRow(modifier = Modifier.fillMaxWidth()) {
                        val modes = listOf(
                            TransportMode.WS to "WebSocket",
                            TransportMode.SSE to "HTTP/2 SSE",
                            TransportMode.WEBRTC to "WebRTC",
                        )
                        modes.forEachIndexed { index, (mode, label) ->
                            SegmentedButton(
                                selected = prefs.transportMode == mode,
                                onClick = { onSelectTransport(mode) },
                                shape = SegmentedButtonDefaults.itemShape(index = index, count = modes.size),
                                label = { Text(label, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                            )
                        }
                    }

                    HorizontalDivider(
                        modifier = Modifier.padding(vertical = 12.dp),
                        color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f),
                    )

                    FlSettingRow(
                        icon = Icons.Rounded.Mic,
                        title = "语音识别模型（ASR）",
                        subtitle = "当前：$activeAsrLabel",
                    )
                    val asrModels = voiceConfig?.asrModels.orEmpty()
                    if (asrModels.isNotEmpty()) {
                        FlowRow(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            asrModels.forEach { asr ->
                                FilterChip(
                                    selected = prefs.selectedAsrId == asr.id,
                                    onClick = { onSelectAsr(asr.id) },
                                    label = {
                                        Text(
                                            text = if (asr.isFree) "${asr.label} · 免费" else asr.label,
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                    },
                                )
                            }
                        }
                    }

                    HorizontalDivider(
                        modifier = Modifier.padding(vertical = 12.dp),
                        color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f),
                    )

                    FlSettingRow(
                        icon = Icons.Rounded.Speed,
                        title = "播报语速",
                        subtitle = "${"%.1f".format(prefs.speechSpeed)}x（服务端原生合成）",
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
                        subtitle = "当前：$activeVoiceLabel · 点击音色即选中并试听",
                    )
                    val systemVoices = voiceConfig?.systemVoices.orEmpty()
                    if (systemVoices.isNotEmpty()) {
                        FlowRow(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            systemVoices.forEach { voice ->
                                val selected = prefs.selectedVoiceIsSystem && prefs.selectedVoiceId == voice.id
                                val isLoading = previewLoadingVoiceId == voice.id
                                val isPlaying = previewPlayingVoiceId == voice.id
                                FilterChip(
                                    selected = selected,
                                    onClick = {
                                        onSelectVoice(voice.id, true)
                                        if (isPlaying) {
                                            onStopPreview()
                                        } else {
                                            onPreviewVoice(voice.id, true)
                                        }
                                    },
                                    label = {
                                        Text(
                                            text = voice.label,
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                    },
                                    trailingIcon = {
                                        when {
                                            isLoading -> CircularProgressIndicator(
                                                modifier = Modifier.size(14.dp),
                                                strokeWidth = 2.dp,
                                            )
                                            isPlaying -> Icon(
                                                imageVector = Icons.Rounded.Stop,
                                                contentDescription = "停止试听",
                                                modifier = Modifier.size(16.dp),
                                            )
                                            else -> Icon(
                                                imageVector = Icons.AutoMirrored.Rounded.VolumeUp,
                                                contentDescription = "试听",
                                                modifier = Modifier.size(15.dp),
                                            )
                                        }
                                    },
                                )
                            }
                        }
                    }

                    val customVoices = voiceConfig?.voices?.filter { it.status == "ready" }.orEmpty()
                    if (customVoices.isNotEmpty()) {
                        HorizontalDivider(
                            modifier = Modifier.padding(vertical = 12.dp),
                            color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f),
                        )
                        FlSettingRow(
                            icon = Icons.Rounded.GraphicEq,
                            title = "我的专属音色",
                            subtitle = "共 ${customVoices.size} 个就绪音色 · 点击切换并试听",
                        )
                        Column(
                            modifier = Modifier.fillMaxWidth(),
                            verticalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            customVoices.forEach { voice ->
                                val selected = !prefs.selectedVoiceIsSystem && prefs.selectedVoiceId == voice.id
                                val isLoading = previewLoadingVoiceId == voice.id
                                val isPlaying = previewPlayingVoiceId == voice.id
                                Surface(
                                    shape = RoundedCornerShape(16.dp),
                                    color = if (selected) {
                                        MaterialTheme.colorScheme.primaryContainer.copy(alpha = 0.6f)
                                    } else {
                                        MaterialTheme.colorScheme.surfaceContainer
                                    },
                                    border = if (selected) {
                                        BorderStroke(1.dp, MaterialTheme.colorScheme.primary.copy(alpha = 0.5f))
                                    } else {
                                        null
                                    },
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .clip(RoundedCornerShape(16.dp))
                                        .clickable {
                                            onSelectVoice(voice.id, false)
                                            if (isPlaying) {
                                                onStopPreview()
                                            } else {
                                                onPreviewVoice(voice.id, false)
                                            }
                                        },
                                ) {
                                    Row(
                                        modifier = Modifier
                                            .fillMaxWidth()
                                            .padding(start = 6.dp, end = 8.dp, top = 8.dp, bottom = 8.dp),
                                        verticalAlignment = Alignment.CenterVertically,
                                    ) {
                                        RadioButton(
                                            selected = selected,
                                            onClick = {
                                                onSelectVoice(voice.id, false)
                                                onPreviewVoice(voice.id, false)
                                            },
                                        )
                                        Column(modifier = Modifier.weight(1f)) {
                                            Text(
                                                text = voice.name,
                                                style = MaterialTheme.typography.bodyMedium,
                                                fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium,
                                                color = MaterialTheme.colorScheme.onSurface,
                                                maxLines = 1,
                                                overflow = TextOverflow.Ellipsis,
                                            )
                                            Text(
                                                text = if (voice.isLocal) "自有音色包" else "云端复刻音色",
                                                style = MaterialTheme.typography.labelSmall,
                                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                                maxLines = 1,
                                                overflow = TextOverflow.Ellipsis,
                                            )
                                        }
                                        Spacer(modifier = Modifier.width(6.dp))
                                        IconButton(
                                            onClick = {
                                                if (isPlaying) onStopPreview() else onPreviewVoice(voice.id, false)
                                            },
                                            modifier = Modifier.size(38.dp),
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
                                                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                                    modifier = Modifier.size(20.dp),
                                                )
                                            }
                                        }
                                    }
                                }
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

            // 3. 系统主题与 Material You 外观
            item { FlSectionHeader(title = "外观与主题（Material You）") }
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

            // 4. 应用内更新
            item { FlSectionHeader(title = "应用更新") }
            item {
                FlTonalCard(modifier = Modifier.fillMaxWidth()) {
                    FlSettingRow(
                        icon = Icons.Rounded.SystemUpdate,
                        title = "当前版本 v${BuildConfig.VERSION_NAME} (Build #${BuildConfig.VERSION_CODE})",
                        subtitle = "直连 GitHub Releases (android-dev) 覆盖安装，保留登录态",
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
                                text = "正在检查 GitHub 最新构建…",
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
                                    "请在系统设置中允许「安装未知应用」，返回后点击下方按钮即可安装。"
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
