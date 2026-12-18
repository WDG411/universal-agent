package com.agentreact.android.ui.settings

import android.net.Uri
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
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentreact.android.core.media.DeviceMediaRepository
import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.VoiceModelOption
import com.agentreact.android.core.network.VoiceProfile
import com.agentreact.android.ui.theme.AppMonoTypography
import com.agentreact.android.ui.theme.FlPickerField
import com.agentreact.android.ui.theme.LocalAppFeedback
import kotlinx.coroutines.launch
import kotlin.math.roundToInt

private const val DEFAULT_PREVIEW_SENTENCE =
    "你好，我是你的智能助手，现在正在为你播报这段自定义试听内容。"

@Composable
internal fun SettingsVoiceSubPage(
    prefs: AppPreferences,
    preview: VoicePreviewUiState,
    activeSystemVoice: VoiceModelOption?,
    activeCustomVoice: VoiceProfile?,
    customVoices: List<VoiceProfile> = emptyList(),
    activeVoiceLabel: String,
    voiceUnavailableReason: String?,
    onRefreshAll: () -> Unit,
    onSelectSpeed: (Float) -> Unit,
    onSelectVoice: (voiceId: String, isSystem: Boolean) -> Unit = { _, _ -> },
    onOpenVoicePicker: () -> Unit,
    onPreviewVoice: (voiceId: String, isSystem: Boolean, customText: String?) -> Unit,
    onStopPreview: () -> Unit,
    onEnrollVoice: (
        name: String,
        refText: String,
        fileName: String,
        mimeType: String,
        bytes: ByteArray,
        onSuccess: (createdVoiceId: String) -> Unit,
        onError: (String) -> Unit,
    ) -> Unit = { _, _, _, _, _, _, _ -> },
    onDeleteVoice: (
        voiceId: String,
        onSuccess: () -> Unit,
        onError: (String) -> Unit,
    ) -> Unit = { _, _, _ -> },
    onClearPreviewError: () -> Unit = {},
) {
    val appFeedback = LocalAppFeedback.current
    val context = LocalContext.current
    val uiScope = rememberCoroutineScope()
    val mediaRepo = remember(context.applicationContext) {
        DeviceMediaRepository(context.applicationContext)
    }
    LaunchedEffect(preview.error, appFeedback) {
        val err = preview.error?.trim()
        if (!err.isNullOrEmpty() && appFeedback != null) {
            appFeedback.showError(err)
            onClearPreviewError()
        }
    }
    var draftSpeechSpeed by remember(prefs.speechSpeed) {
        mutableFloatStateOf(prefs.speechSpeed)
    }
    var customPreviewText by remember { mutableStateOf(DEFAULT_PREVIEW_SENTENCE) }
    var showEnrollDialog by remember { mutableStateOf(false) }
    var enrolling by remember { mutableStateOf(false) }
    var enrollError by remember { mutableStateOf<String?>(null) }
    var deletingVoiceId by remember { mutableStateOf<String?>(null) }

    val selectionState = resolveActiveVoiceSelection(
        activeSystemVoice = activeSystemVoice,
        activeCustomVoice = activeCustomVoice,
        preview = preview,
    )
    val activeVoiceId = selectionState.activeVoiceId
    val activeIsSystem = selectionState.isSystem
    val activeLoading = selectionState.isLoading
    val activePlaying = selectionState.isPlaying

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

                    VoiceCloneSection(
                        customVoices = customVoices,
                        selectedVoiceId = if (!activeIsSystem) prefs.selectedVoiceId else null,
                        preview = preview,
                        deletingVoiceId = deletingVoiceId,
                        onOpenEnrollDialog = {
                            enrollError = null
                            showEnrollDialog = true
                        },
                        onSelectVoice = { id -> onSelectVoice(id, false) },
                        onTogglePreview = { id ->
                            if (preview.loadingVoiceId == id || preview.playingVoiceId == id) {
                                onStopPreview()
                            } else {
                                onPreviewVoice(id, false, null)
                            }
                        },
                        onDeleteVoice = { id ->
                            deletingVoiceId = id
                            onDeleteVoice(
                                id,
                                {
                                    deletingVoiceId = null
                                    appFeedback?.showSuccess("已删除克隆音色")
                                },
                                { err ->
                                    deletingVoiceId = null
                                    appFeedback?.showError(err)
                                },
                            )
                        },
                    )

                    if (appFeedback == null && !preview.error.isNullOrBlank()) {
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

    if (showEnrollDialog) {
        VoiceEnrollDialog(
            busy = enrolling,
            errorMessage = enrollError,
            onDismiss = {
                if (!enrolling) {
                    showEnrollDialog = false
                    enrollError = null
                }
            },
            onSubmit = { voiceName, refText, audioUri ->
                enrolling = true
                enrollError = null
                uiScope.launch {
                    runCatching { mediaRepo.readUploadFile(audioUri) }
                        .onSuccess { file ->
                            onEnrollVoice(
                                voiceName,
                                refText,
                                file.fileName,
                                file.mimeType,
                                file.bytes,
                                {
                                    enrolling = false
                                    showEnrollDialog = false
                                    enrollError = null
                                    appFeedback?.showSuccess("已新增克隆音色「$voiceName」")
                                },
                                { err ->
                                    enrolling = false
                                    enrollError = err
                                },
                            )
                        }
                        .onFailure { err ->
                            enrolling = false
                            enrollError = err.message ?: "读取音频文件失败"
                        }
                }
            },
        )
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
            onValueChange = { onSpeedDraftChange(((it * 10f).roundToInt() / 10f).coerceIn(0.8f, 1.4f)) },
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
                    text = formatCustomPreviewStatusLabel(
                        activeVoiceLabel = activeVoiceLabel,
                        draftSpeechSpeed = draftSpeechSpeed,
                        activeLoading = activeLoading,
                        activePlaying = activePlaying,
                    ),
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

internal data class ActiveVoiceSelectionState(
    val activeVoiceId: String?,
    val isSystem: Boolean,
    val isLoading: Boolean,
    val isPlaying: Boolean,
)

internal enum class VoicePreviewToggleAction {
    NONE,
    START,
    STOP,
}

internal fun resolveActiveVoiceSelection(
    activeSystemVoice: VoiceModelOption?,
    activeCustomVoice: VoiceProfile?,
    preview: VoicePreviewUiState,
): ActiveVoiceSelectionState {
    val activeVoiceId = activeSystemVoice?.id ?: activeCustomVoice?.id
    val isSystem = activeSystemVoice != null
    return ActiveVoiceSelectionState(
        activeVoiceId = activeVoiceId,
        isSystem = isSystem,
        isLoading = activeVoiceId != null && preview.loadingVoiceId == activeVoiceId,
        isPlaying = activeVoiceId != null && preview.playingVoiceId == activeVoiceId,
    )
}

internal fun resolveVoicePreviewToggleAction(
    targetVoiceId: String?,
    preview: VoicePreviewUiState,
): VoicePreviewToggleAction {
    if (targetVoiceId.isNullOrBlank()) return VoicePreviewToggleAction.NONE
    return if (preview.loadingVoiceId == targetVoiceId || preview.playingVoiceId == targetVoiceId) {
        VoicePreviewToggleAction.STOP
    } else {
        VoicePreviewToggleAction.START
    }
}

internal fun clampCustomPreviewInput(current: String, incoming: String, maxChars: Int = 120): String =
    if (incoming.length <= maxChars) incoming else current

internal fun formatCustomPreviewStatusLabel(
    activeVoiceLabel: String,
    draftSpeechSpeed: Float,
    activeLoading: Boolean,
    activePlaying: Boolean,
): String = when {
    activePlaying -> "正在以 ${"%.1f".format(draftSpeechSpeed)}x 语速试听..."
    activeLoading -> "正在合成试听音频..."
    else -> "当前：$activeVoiceLabel · ${"%.1f".format(draftSpeechSpeed)}x"
}
