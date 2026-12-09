package com.agentreact.android.ui.settings

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.rounded.AccountCircle
import androidx.compose.material.icons.rounded.Cloud
import androidx.compose.material.icons.rounded.ColorLens
import androidx.compose.material.icons.rounded.DarkMode
import androidx.compose.material.icons.rounded.GraphicEq
import androidx.compose.material.icons.rounded.Mic
import androidx.compose.material.icons.rounded.RecordVoiceOver
import androidx.compose.material.icons.rounded.Speed
import androidx.compose.material.icons.rounded.SystemUpdate
import androidx.compose.material.icons.rounded.WifiTethering
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Slider
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.agentreact.android.BuildConfig
import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.ThemeMode
import com.agentreact.android.core.network.TransportMode
import com.agentreact.android.core.network.VoiceConfiguration
import com.agentreact.android.core.update.UpdateInfo
import com.agentreact.android.core.update.UpdateState
import com.agentreact.android.ui.theme.FlSectionHeader
import com.agentreact.android.ui.theme.FlSettingRow
import com.agentreact.android.ui.theme.FlTonalCard
import java.io.File

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SettingsScreen(
    prefs: AppPreferences,
    voiceConfig: VoiceConfiguration?,
    statusMessage: String?,
    updateState: UpdateState,
    onBack: () -> Unit,
    onSaveServerUrl: (String) -> Unit,
    onLogout: () -> Unit,
    onSelectAsr: (asrId: String) -> Unit,
    onSelectVoice: (voiceId: String, isSystem: Boolean) -> Unit,
    onSelectSpeed: (Float) -> Unit,
    onSelectTransport: (TransportMode) -> Unit,
    onSelectThemeMode: (ThemeMode) -> Unit,
    onToggleDynamicColor: (Boolean) -> Unit,
    onToggleAmoledBlack: (Boolean) -> Unit,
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
                    Spacer(modifier = Modifier.height(10.dp))
                    FlSettingRow(
                        icon = Icons.Rounded.Cloud,
                        title = "服务端地址（IPv6 优先）",
                        subtitle = prefs.serverUrl,
                    )
                    OutlinedTextField(
                        value = serverDraft,
                        onValueChange = { serverDraft = it },
                        singleLine = true,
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
                        subtitle = if (prefs.transportMode == TransportMode.SSE) {
                            "一期：HTTP/2 单连接 SSE（已就绪）"
                        } else {
                            "二期目标：WebRTC / LiveKit（UDP 全双工抗弱网）"
                        },
                    )
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        FilterChip(
                            selected = prefs.transportMode == TransportMode.SSE,
                            onClick = { onSelectTransport(TransportMode.SSE) },
                            label = { Text("HTTP/2 SSE") },
                        )
                        FilterChip(
                            selected = prefs.transportMode == TransportMode.WEBRTC,
                            onClick = { onSelectTransport(TransportMode.WEBRTC) },
                            label = { Text("WebRTC (二期)") },
                        )
                    }

                    Spacer(modifier = Modifier.height(12.dp))
                    FlSettingRow(
                        icon = Icons.Rounded.Mic,
                        title = "语音识别模型（ASR）",
                        subtitle = "当前：$activeAsrLabel",
                    )
                    val asrModels = voiceConfig?.asrModels.orEmpty()
                    if (asrModels.isNotEmpty()) {
                        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                            asrModels.chunked(2).forEach { rowItems ->
                                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                    rowItems.forEach { asr ->
                                        FilterChip(
                                            selected = prefs.selectedAsrId == asr.id,
                                            onClick = { onSelectAsr(asr.id) },
                                            label = {
                                                Text(if (asr.isFree) "${asr.label} · 免费" else asr.label)
                                            },
                                        )
                                    }
                                }
                            }
                        }
                    }

                    Spacer(modifier = Modifier.height(12.dp))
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

                    Spacer(modifier = Modifier.height(8.dp))
                    FlSettingRow(
                        icon = Icons.Rounded.RecordVoiceOver,
                        title = "播报音色",
                        subtitle = "当前：$activeVoiceLabel",
                    )
                    val systemVoices = voiceConfig?.systemVoices.orEmpty()
                    if (systemVoices.isNotEmpty()) {
                        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                            systemVoices.chunked(3).forEach { rowItems ->
                                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                    rowItems.forEach { voice ->
                                        FilterChip(
                                            selected = prefs.selectedVoiceIsSystem && prefs.selectedVoiceId == voice.id,
                                            onClick = { onSelectVoice(voice.id, true) },
                                            label = { Text(voice.label) },
                                        )
                                    }
                                }
                            }
                        }
                    }
                    val customVoices = voiceConfig?.voices?.filter { it.status == "ready" }.orEmpty()
                    if (customVoices.isNotEmpty()) {
                        Spacer(modifier = Modifier.height(8.dp))
                        FlSettingRow(
                            icon = Icons.Rounded.GraphicEq,
                            title = "我的专属音色",
                            subtitle = "自有 ONNX / GPT-SoVITS 与云端复刻音色",
                        )
                        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                            customVoices.chunked(2).forEach { rowItems ->
                                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                    rowItems.forEach { voice ->
                                        FilterChip(
                                            selected = !prefs.selectedVoiceIsSystem && prefs.selectedVoiceId == voice.id,
                                            onClick = { onSelectVoice(voice.id, false) },
                                            label = { Text(voice.name) },
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // 3. FlClash 风格外观与 Material You 主题
            item { FlSectionHeader(title = "外观与主题（Material You）") }
            item {
                FlTonalCard(modifier = Modifier.fillMaxWidth()) {
                    FlSettingRow(
                        icon = Icons.Rounded.ColorLens,
                        title = "壁纸动态取色",
                        subtitle = "Android 12+ 自动提取系统壁纸色阶",
                        trailing = {
                            Switch(
                                checked = prefs.dynamicColor,
                                onCheckedChange = onToggleDynamicColor,
                            )
                        },
                    )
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
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        listOf(
                            ThemeMode.SYSTEM to "跟随系统",
                            ThemeMode.LIGHT to "浅色",
                            ThemeMode.DARK to "深色",
                        ).forEach { (mode, label) ->
                            FilterChip(
                                selected = prefs.themeMode == mode,
                                onClick = { onSelectThemeMode(mode) },
                                label = { Text(label) },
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
