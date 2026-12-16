package com.agentreact.android.ui.settings

import android.content.ClipData
import android.content.ClipboardManager
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.agentreact.android.BuildConfig
import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.VoiceModelOption
import com.agentreact.android.core.network.VoiceProfile
import com.agentreact.android.ui.theme.AppMonoTypography
import com.agentreact.android.ui.theme.FlSheetSearchBar

@Composable
internal fun SettingsLanguageDialog(
    onDismiss: () -> Unit,
) {
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("应用语言", fontWeight = FontWeight.SemiBold) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                PickerOptionCard(
                    title = "中文 (简体中文)",
                    subtitle = "当前默认界面语言",
                    selected = true,
                    onClick = onDismiss,
                )
                Text(
                    text = "当前版本仅提供简体中文界面；对话与语音识别会自动适配你输入的语言内容。",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        },
        confirmButton = {
            TextButton(onClick = onDismiss) {
                Text("确定", fontWeight = FontWeight.SemiBold)
            }
        },
    )
}

@Composable
internal fun SettingsTermsDialog(
    knowledgeEnabled: Boolean = true,
    onDismiss: () -> Unit,
) {
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("服务协议与隐私说明", fontWeight = FontWeight.SemiBold) },
        text = {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(max = 360.dp)
                    .verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Text(
                    text = if (knowledgeEnabled) {
                        "1. 服务范围\n本客户端用于连接你所配置的智能体服务端，提供对话、知识库检索、模型目录配置及实时语音交互能力。"
                    } else {
                        "1. 服务范围\n本客户端用于连接你所配置的智能体服务端，提供对话、模型目录配置及实时语音交互能力。"
                    },
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurface,
                )
                Text(
                    text = if (knowledgeEnabled) {
                        "2. 账号与数据同步\n登录凭证仅用于与当前配置的服务端鉴权并同步你的会话记录与知识库配置；修改服务端地址或退出登录后，本地会话状态将按服务端策略更新。"
                    } else {
                        "2. 账号与数据同步\n登录凭证仅用于与当前配置的服务端鉴权并同步你的会话记录与个人配置；修改服务端地址或退出登录后，本地会话状态将按服务端策略更新。"
                    },
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurface,
                )
                Text(
                    text = "3. 语音与多媒体权限\n麦克风与附件读取权限仅在你主动发起语音通话、语音试听或上传附件时使用，不会在后台静默采集。",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurface,
                )
                Text(
                    text = "4. 内容免责\n由模型生成的回答、检索摘要及语音合成结果仅供参考，涉及关键决策请结合原始资料独立核验。",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurface,
                )
            }
        },
        confirmButton = {
            TextButton(onClick = onDismiss) {
                Text("我已知晓", fontWeight = FontWeight.SemiBold)
            }
        },
    )
}

@Composable
internal fun SettingsHelpFeedbackDialog(
    username: String,
    serverUrl: String,
    onDismiss: () -> Unit,
    onCheckUpdate: () -> Unit,
) {
    val context = LocalContext.current
    var copiedFeedback by remember { mutableStateOf(false) }

    val diagnosticSummary = remember(username, serverUrl) {
        buildString {
            appendLine("应用版本：v${BuildConfig.VERSION_NAME} (Build #${BuildConfig.VERSION_CODE})")
            appendLine("服务端地址：${serverUrl.ifBlank { "未配置" }}")
            append("当前账号：${username.ifBlank { "未登录" }}")
        }
    }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("帮助与反馈", fontWeight = FontWeight.SemiBold) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text(
                    text = diagnosticSummary,
                    style = AppMonoTypography.monoSmall,
                    color = MaterialTheme.colorScheme.onSurface,
                )
                Text(
                    text = "常见问题排查：\n• 若模型或音色列表为空，请先在「账号与服务」确认服务端地址可达后下拉/点击刷新。\n• 若语音通话无声，请检查系统麦克风权限与当前所选播报音色状态。",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                if (copiedFeedback) {
                    Text(
                        text = "已复制环境诊断信息到剪贴板，可在反馈问题时直接粘贴。",
                        style = MaterialTheme.typography.labelSmall,
                        color = MaterialTheme.colorScheme.primary,
                    )
                }
            }
        },
        confirmButton = {
            TextButton(
                onClick = {
                    val clipboard = context.getSystemService(ClipboardManager::class.java)
                    clipboard?.setPrimaryClip(ClipData.newPlainText("agent_react_diagnostics", diagnosticSummary))
                    copiedFeedback = true
                },
            ) {
                Text(if (copiedFeedback) "已复制诊断信息" else "复制诊断信息", fontWeight = FontWeight.SemiBold)
            }
        },
        dismissButton = {
            TextButton(onClick = onCheckUpdate) {
                Text("检查更新")
            }
        },
    )
}

@Composable
internal fun SettingsLogoutDialog(
    knowledgeEnabled: Boolean = true,
    onDismiss: () -> Unit,
    onConfirmLogout: () -> Unit,
) {
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("退出登录", fontWeight = FontWeight.SemiBold) },
        text = {
            Text(
                if (knowledgeEnabled) {
                    "确定要退出当前账号吗？退出后需要重新登录以同步对话与知识库。"
                } else {
                    "确定要退出当前账号吗？退出后需要重新登录以同步对话数据。"
                },
            )
        },
        confirmButton = {
            TextButton(onClick = onConfirmLogout) {
                Text("退出登录", color = MaterialTheme.colorScheme.error, fontWeight = FontWeight.SemiBold)
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) {
                Text("取消")
            }
        },
    )
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun VoicePickerModalSheet(
    activeSheet: VoicePickerSheet,
    prefs: AppPreferences,
    systemVoices: List<VoiceModelOption>,
    customVoices: List<VoiceProfile>,
    preview: VoicePreviewUiState,
    onDismiss: () -> Unit,
    onSelectVoice: (voiceId: String, isSystem: Boolean) -> Unit,
    onPreviewVoice: (voiceId: String, isSystem: Boolean, customText: String?) -> Unit,
    onStopPreview: () -> Unit,
) {
    ModalBottomSheet(
        onDismissRequest = onDismiss,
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
                if (q.isEmpty()) {
                    systemVoices
                } else {
                    systemVoices.filter { it.label.lowercase().contains(q) || it.id.lowercase().contains(q) }
                }
            }
            val filteredCustomVoices = remember(customVoices, q) {
                if (q.isEmpty()) {
                    customVoices
                } else {
                    customVoices.filter { it.name.lowercase().contains(q) || it.id.lowercase().contains(q) }
                }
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
                                onClick = { onSelectVoice(voice.id, true) },
                                trailing = {
                                    VoicePreviewIconButton(
                                        isLoading = isLoading,
                                        isPlaying = isPlaying,
                                        onClick = {
                                            if (isLoading || isPlaying) {
                                                onStopPreview()
                                            } else {
                                                onPreviewVoice(voice.id, true, null)
                                            }
                                        },
                                    )
                                },
                            )
                        }
                        items(filteredCustomVoices, key = { "custom_${it.id}" }) { voice ->
                            CustomVoicePickerItem(
                                voice = voice,
                                selected = !prefs.selectedVoiceIsSystem && prefs.selectedVoiceId == voice.id,
                                preview = preview,
                                onSelect = { onSelectVoice(voice.id, false) },
                                onPreview = { onPreviewVoice(voice.id, false, null) },
                                onStopPreview = onStopPreview,
                            )
                        }
                    }

                    VoicePickerSheet.CUSTOM_VOICE -> {
                        items(filteredCustomVoices, key = { it.id }) { voice ->
                            CustomVoicePickerItem(
                                voice = voice,
                                selected = !prefs.selectedVoiceIsSystem && prefs.selectedVoiceId == voice.id,
                                preview = preview,
                                onSelect = { onSelectVoice(voice.id, false) },
                                onPreview = { onPreviewVoice(voice.id, false, null) },
                                onStopPreview = onStopPreview,
                            )
                        }
                    }

                    VoicePickerSheet.NONE -> Unit
                }
            }
        }
    }
}

@Composable
private fun CustomVoicePickerItem(
    voice: VoiceProfile,
    selected: Boolean,
    preview: VoicePreviewUiState,
    onSelect: () -> Unit,
    onPreview: () -> Unit,
    onStopPreview: () -> Unit,
) {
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
        selected = selected,
        enabled = ready,
        onClick = { if (ready) onSelect() },
        trailing = if (ready) {
            {
                VoicePreviewIconButton(
                    isLoading = isLoading,
                    isPlaying = isPlaying,
                    onClick = {
                        if (isLoading || isPlaying) onStopPreview() else onPreview()
                    },
                )
            }
        } else {
            null
        },
    )
}
