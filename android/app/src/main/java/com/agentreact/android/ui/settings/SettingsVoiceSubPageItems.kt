package com.agentreact.android.ui.settings

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.CheckCircle
import androidx.compose.material.icons.rounded.DeleteOutline
import androidx.compose.material.icons.rounded.GraphicEq
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentreact.android.core.network.VoiceProfile

private const val VOICE_CLONE_UPLOAD_SUBTITLE =
    "上传 3~30 秒清晰人声录音（建议 5~15 秒），支持自动识别参考文本并立即启用"

@Composable
internal fun VoiceCloneSection(
    customVoices: List<VoiceProfile>,
    selectedVoiceId: String?,
    preview: VoicePreviewUiState,
    deletingVoiceId: String?,
    onOpenEnrollDialog: () -> Unit,
    onSelectVoice: (String) -> Unit,
    onTogglePreview: (String) -> Unit,
    onDeleteVoice: (String) -> Unit,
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
                text = "克隆音色",
                style = MaterialTheme.typography.titleMedium,
                fontWeight = FontWeight.SemiBold,
                color = MaterialTheme.colorScheme.onSurface,
            )
        }

        DashedUploadBox(
            icon = Icons.Rounded.GraphicEq,
            iconBg = MaterialTheme.colorScheme.surfaceContainer,
            iconTint = MaterialTheme.colorScheme.primary,
            title = "上传参考音频新增音色",
            subtitle = VOICE_CLONE_UPLOAD_SUBTITLE,
            actionLabel = "新增音色",
            onClick = onOpenEnrollDialog,
        )

        customVoices.forEach { voice ->
            val ready = voice.status == "ready"
            val isSelected = selectedVoiceId == voice.id
            val isPreviewBusy = preview.loadingVoiceId == voice.id || preview.playingVoiceId == voice.id
            val isDeleting = deletingVoiceId == voice.id
            Surface(
                shape = RoundedCornerShape(14.dp),
                color = if (isSelected) {
                    MaterialTheme.colorScheme.secondaryContainer.copy(alpha = 0.55f)
                } else {
                    MaterialTheme.colorScheme.surfaceContainerLow
                },
                border = BorderStroke(
                    1.dp,
                    if (isSelected) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.outlineVariant,
                ),
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(14.dp))
                    .clickable(enabled = ready && !isDeleting) { onSelectVoice(voice.id) },
            ) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 12.dp, vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Column(modifier = Modifier.weight(1f)) {
                        Text(
                            text = voice.name,
                            style = MaterialTheme.typography.bodyMedium,
                            fontWeight = FontWeight.SemiBold,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        Text(
                            text = if (ready) "已就绪 · 点击设为当前音色" else "状态：${voice.status}",
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    if (isSelected) {
                        Icon(
                            imageVector = Icons.Rounded.CheckCircle,
                            contentDescription = "已选中",
                            tint = MaterialTheme.colorScheme.primary,
                            modifier = Modifier.size(18.dp),
                        )
                    }
                    if (ready) {
                        VoicePreviewIconButton(
                            isLoading = preview.loadingVoiceId == voice.id,
                            isPlaying = preview.playingVoiceId == voice.id,
                            onClick = { onTogglePreview(voice.id) },
                        )
                    }
                    IconButton(
                        onClick = { onDeleteVoice(voice.id) },
                        enabled = !isDeleting && !isPreviewBusy,
                        modifier = Modifier.size(34.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.DeleteOutline,
                            contentDescription = "删除音色",
                            tint = MaterialTheme.colorScheme.error,
                            modifier = Modifier.size(18.dp),
                        )
                    }
                }
            }
        }
    }
}
