package com.agentreact.android.ui.settings

import androidx.compose.foundation.BorderStroke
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
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Campaign
import androidx.compose.material.icons.rounded.GraphicEq
import androidx.compose.material.icons.rounded.Memory
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.RecordVoiceOver
import androidx.compose.material.icons.rounded.Speed
import androidx.compose.material.icons.rounded.Stop
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Slider
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.VoiceModelOption
import com.agentreact.android.core.network.VoiceProfile
import com.agentreact.android.ui.theme.AppMonoTypography
import com.agentreact.android.ui.theme.FlPickerField

private const val DEFAULT_PREVIEW_SENTENCE =
    "你好，我是你的智能助手，现在正在为你播报这段自定义试听内容。"
private const val VOICE_CLONE_UNAVAILABLE_NOTICE =
    "云端音色复刻接口尚未开放，当前请选用下方预置音色"
private const val LOCAL_MODEL_UPLOAD_NOTICE =
    "本地模型文件上传暂未开放，请前往模型配置添加自定义 API 模型"

@Composable
internal fun SettingsVoiceSubPage(
    prefs: AppPreferences,
    preview: VoicePreviewUiState,
    activeSystemVoice: VoiceModelOption?,
    activeCustomVoice: VoiceProfile?,
    activeVoiceLabel: String,
    voiceUnavailableReason: String?,
    onRefreshAll: () -> Unit,
    onSelectSpeed: (Float) -> Unit,
    onOpenVoicePicker: () -> Unit,
    onPreviewVoice: (voiceId: String, isSystem: Boolean, customText: String?) -> Unit,
    onStopPreview: () -> Unit,
    onOpenModelsConfig: () -> Unit,
) {
    var draftSpeechSpeed by remember(prefs.speechSpeed) {
        mutableFloatStateOf(prefs.speechSpeed)
    }
    var customPreviewText by remember { mutableStateOf(DEFAULT_PREVIEW_SENTENCE) }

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
                        TextButton(onClick = onRefreshAll) {
                            Text("刷新")
                        }
                    }
                }
            }
        }

        // Card 1: 播报语速 + 播报音色 + 本地音色与模型说明
        item {
            SettingsGroupCard {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(16.dp),
                    verticalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    VoiceSpeedSection(
                        draftSpeechSpeed = draftSpeechSpeed,
                        onSpeedDraftChange = { draftSpeechSpeed = it },
                        onCommitSpeed = onSelectSpeed,
                    )

                    HorizontalDivider(
                        color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f),
                    )

                    VoiceSelectorSection(
                        activeVoiceLabel = activeVoiceLabel,
                        activeLoading = activeLoading,
                        activePlaying = activePlaying,
                        onOpenVoicePicker = onOpenVoicePicker,
                        onTogglePreview = {
                            if (activeVoiceId != null) {
                                if (activeLoading || activePlaying) {
                                    onStopPreview()
                                } else {
                                    onPreviewVoice(activeVoiceId, activeIsSystem, null)
                                }
                            }
                        },
                    )

                    HorizontalDivider(
                        color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f),
                    )

                    VoiceCloneAndCustomModelSection(
                        onOpenVoicePicker = onOpenVoicePicker,
                        onOpenModelsConfig = onOpenModelsConfig,
                    )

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
            CustomPreviewTextCard(
                customPreviewText = customPreviewText,
                activeVoiceLabel = activeVoiceLabel,
                draftSpeechSpeed = draftSpeechSpeed,
                activeLoading = activeLoading,
                activePlaying = activePlaying,
                onTextChange = { if (it.length <= 120) customPreviewText = it },
                onResetDefault = { customPreviewText = DEFAULT_PREVIEW_SENTENCE },
                onTogglePreview = {
                    if (activeVoiceId != null) {
                        if (activeLoading || activePlaying) {
                            onStopPreview()
                        } else {
                            onPreviewVoice(
                                activeVoiceId,
                                activeIsSystem,
                                customPreviewText.trim().ifBlank { null },
                            )
                        }
                    }
                },
            )
        }
    }
}

@Composable
private fun VoiceSpeedSection(
    draftSpeechSpeed: Float,
    onSpeedDraftChange: (Float) -> Unit,
    onCommitSpeed: (Float) -> Unit,
) {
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
            onValueChange = { onSpeedDraftChange((it * 10f).toInt() / 10f) },
            onValueChangeFinished = { onCommitSpeed(draftSpeechSpeed) },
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
                            onSpeedDraftChange(preset)
                            onCommitSpeed(preset)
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
}

@Composable
private fun VoiceSelectorSection(
    activeVoiceLabel: String,
    activeLoading: Boolean,
    activePlaying: Boolean,
    onOpenVoicePicker: () -> Unit,
    onTogglePreview: () -> Unit,
) {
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
                onClick = onOpenVoicePicker,
                modifier = Modifier.weight(1f),
            )
            VoicePreviewIconButton(
                isLoading = activeLoading,
                isPlaying = activePlaying,
                onClick = onTogglePreview,
            )
        }
    }
}

@Composable
private fun VoiceCloneAndCustomModelSection(
    onOpenVoicePicker: () -> Unit,
    onOpenModelsConfig: () -> Unit,
) {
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
                text = "音色复刻与自定义模型",
                style = MaterialTheme.typography.titleMedium,
                fontWeight = FontWeight.SemiBold,
                color = MaterialTheme.colorScheme.onSurface,
            )
        }

        Surface(
            shape = RoundedCornerShape(16.dp),
            color = MaterialTheme.colorScheme.surfaceContainerLow,
            border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant),
            modifier = Modifier.fillMaxWidth(),
        ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(12.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    Text(
                        text = "云端音色复刻",
                        style = MaterialTheme.typography.labelLarge,
                        fontWeight = FontWeight.SemiBold,
                        color = MaterialTheme.colorScheme.onSurface,
                    )
                    Button(
                        onClick = {},
                        enabled = false,
                        shape = CircleShape,
                        contentPadding = PaddingValues(horizontal = 12.dp, vertical = 4.dp),
                        modifier = Modifier.height(32.dp),
                    ) {
                        Text(
                            text = "复刻音色（暂未开放）",
                            style = MaterialTheme.typography.labelSmall,
                        )
                    }
                }
                Text(
                    text = VOICE_CLONE_UNAVAILABLE_NOTICE,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                TextButton(
                    onClick = onOpenVoicePicker,
                    contentPadding = PaddingValues(horizontal = 4.dp, vertical = 0.dp),
                ) {
                    Text(
                        text = "选用预置音色",
                        style = MaterialTheme.typography.labelMedium,
                    )
                }
            }
        }

        DashedUploadBox(
            icon = Icons.Rounded.Memory,
            iconBg = MaterialTheme.colorScheme.surfaceContainer,
            iconTint = MaterialTheme.colorScheme.onSurface,
            title = "自定义 API 模型配置",
            subtitle = LOCAL_MODEL_UPLOAD_NOTICE,
            actionLabel = "前往配置",
            onClick = onOpenModelsConfig,
        )
    }
}

@Composable
private fun CustomPreviewTextCard(
    customPreviewText: String,
    activeVoiceLabel: String,
    draftSpeechSpeed: Float,
    activeLoading: Boolean,
    activePlaying: Boolean,
    onTextChange: (String) -> Unit,
    onResetDefault: () -> Unit,
    onTogglePreview: () -> Unit,
) {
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
                        .clickable(onClick = onResetDefault)
                        .padding(horizontal = 6.dp, vertical = 4.dp),
                )
            }

            OutlinedTextField(
                value = customPreviewText,
                onValueChange = onTextChange,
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
                    text = when {
                        activePlaying -> "正在以 ${"%.1f".format(draftSpeechSpeed)}x 语速试听..."
                        activeLoading -> "正在合成试听音频..."
                        else -> "当前：$activeVoiceLabel · ${"%.1f".format(draftSpeechSpeed)}x"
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
                    onClick = onTogglePreview,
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
