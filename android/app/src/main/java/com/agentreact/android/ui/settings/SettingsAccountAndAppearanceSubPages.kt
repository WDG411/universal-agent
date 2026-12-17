package com.agentreact.android.ui.settings

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.tween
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
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.AccountCircle
import androidx.compose.material.icons.rounded.BrightnessAuto
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.Cloud
import androidx.compose.material.icons.rounded.ColorLens
import androidx.compose.material.icons.rounded.DarkMode
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.LightMode
import androidx.compose.material.icons.rounded.SystemUpdate
import androidx.compose.material3.Button
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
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
import com.agentreact.android.core.update.UpdateInfo
import com.agentreact.android.core.update.UpdateState
import com.agentreact.android.ui.theme.ACCENT_PALETTE_OPTIONS
import com.agentreact.android.ui.theme.FlSettingRow
import com.agentreact.android.ui.theme.FlTonalCard
import com.agentreact.android.ui.theme.LocalAppFeedback
import java.io.File

@Composable
internal fun SettingsAccountSubPage(
    prefs: AppPreferences,
    knowledgeEnabled: Boolean = true,
    statusMessage: String?,
    onSaveServerUrl: (String) -> Unit,
    onClearStatusMessage: () -> Unit = {},
) {
    var serverDraft by remember(prefs.serverUrl) { mutableStateOf(prefs.serverUrl) }
    var editingServer by remember { mutableStateOf(false) }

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
                    subtitle = if (knowledgeEnabled) "已连接，对话与知识库同步中" else "已连接，对话数据同步中",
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
                                onSaveServerUrl(serverDraft)
                                editingServer = false
                            },
                            shape = RoundedCornerShape(14.dp),
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Text("保存服务端地址")
                        }
                    }
                }
                val appFeedback = LocalAppFeedback.current
                LaunchedEffect(statusMessage, appFeedback) {
                    val msg = statusMessage?.trim()
                    if (!msg.isNullOrEmpty() && appFeedback != null) {
                        appFeedback.showSuccess(msg)
                        onClearStatusMessage()
                    }
                }
                if (appFeedback == null && !statusMessage.isNullOrBlank()) {
                    Spacer(modifier = Modifier.height(6.dp))
                    Text(
                        text = statusMessage,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.primary,
                    )
                }
            }
        }
    }
}

@Composable
internal fun SettingsAppearanceSubPage(
    prefs: AppPreferences,
    onToggleDynamicColor: (Boolean) -> Unit,
    onSelectAccentKey: (String) -> Unit,
    onToggleAmoledBlack: (Boolean) -> Unit,
    onSelectThemeMode: (ThemeMode) -> Unit,
) {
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
                            onCheckedChange = onToggleDynamicColor,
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
                                            .clickable { onSelectAccentKey(option.key) },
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
                            onCheckedChange = onToggleAmoledBlack,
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
                                .clickable { onSelectThemeMode(mode) },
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

@Composable
internal fun SettingsUpdateSubPage(
    autoDownloadUpdates: Boolean,
    updateState: UpdateState,
    onToggleAutoDownloadUpdates: (Boolean) -> Unit,
    onCheckUpdate: () -> Unit,
    onDownloadUpdate: (UpdateInfo) -> Unit,
    onInstallUpdate: (File) -> Unit,
) {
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
                            checked = autoDownloadUpdates,
                            onCheckedChange = onToggleAutoDownloadUpdates,
                        )
                    },
                )
                Spacer(modifier = Modifier.height(8.dp))
                UpdateStatusSection(
                    updateState = updateState,
                    onCheckUpdate = onCheckUpdate,
                    onDownloadUpdate = onDownloadUpdate,
                    onInstallUpdate = onInstallUpdate,
                )
            }
        }
    }
}
