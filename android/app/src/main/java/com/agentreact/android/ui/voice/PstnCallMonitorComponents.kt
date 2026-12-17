package com.agentreact.android.ui.voice

import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.VolumeOff
import androidx.compose.material.icons.automirrored.rounded.VolumeUp
import androidx.compose.material.icons.rounded.CallEnd
import androidx.compose.material.icons.rounded.RecordVoiceOver
import androidx.compose.material.icons.rounded.SmartToy
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.agentreact.android.voice.PstnCaptionLine
import com.agentreact.android.voice.PstnCaptionSpeaker

@Composable
internal fun PstnCallControlDock(
    monitorAudioEnabled: Boolean,
    humanTakeover: Boolean,
    onToggleMonitorAudio: () -> Unit,
    onToggleTakeover: () -> Unit,
    onHangUp: () -> Unit,
) {
    val listenBg by animateColorAsState(
        targetValue = if (monitorAudioEnabled) {
            MaterialTheme.colorScheme.primaryContainer
        } else {
            MaterialTheme.colorScheme.surfaceContainerHigh
        },
        animationSpec = tween(180),
        label = "listen_btn_bg",
    )
    val listenFg by animateColorAsState(
        targetValue = if (monitorAudioEnabled) {
            MaterialTheme.colorScheme.onPrimaryContainer
        } else {
            MaterialTheme.colorScheme.onSurfaceVariant
        },
        animationSpec = tween(180),
        label = "listen_btn_fg",
    )
    val takeoverBg by animateColorAsState(
        targetValue = if (humanTakeover) {
            MaterialTheme.colorScheme.tertiary
        } else {
            MaterialTheme.colorScheme.primary
        },
        animationSpec = tween(200),
        label = "takeover_btn_bg",
    )
    val takeoverFg by animateColorAsState(
        targetValue = if (humanTakeover) {
            MaterialTheme.colorScheme.onTertiary
        } else {
            MaterialTheme.colorScheme.onPrimary
        },
        animationSpec = tween(200),
        label = "takeover_btn_fg",
    )

    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 4.dp),
        horizontalArrangement = Arrangement.spacedBy(14.dp),
        verticalAlignment = Alignment.Top,
    ) {
        // 左键：实时旁听开关（默认开启）
        Column(
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(5.dp),
        ) {
            Surface(
                shape = CircleShape,
                color = listenBg,
                shadowElevation = if (monitorAudioEnabled) 2.dp else 0.dp,
                modifier = Modifier
                    .size(56.dp)
                    .clip(CircleShape)
                    .clickable(onClick = onToggleMonitorAudio),
            ) {
                Box(contentAlignment = Alignment.Center) {
                    Icon(
                        imageVector = if (monitorAudioEnabled) {
                            Icons.AutoMirrored.Rounded.VolumeUp
                        } else {
                            Icons.AutoMirrored.Rounded.VolumeOff
                        },
                        contentDescription = if (monitorAudioEnabled) "关闭旁听" else "开启旁听",
                        tint = listenFg,
                        modifier = Modifier.size(24.dp),
                    )
                }
            }
            Text(
                text = if (monitorAudioEnabled) "旁听开" else "已静音",
                style = MaterialTheme.typography.labelSmall,
                color = if (monitorAudioEnabled) {
                    MaterialTheme.colorScheme.primary
                } else {
                    MaterialTheme.colorScheme.onSurfaceVariant
                },
            )
        }

        // 中键：我来接管 / 交回 AI
        Column(
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(5.dp),
            modifier = Modifier.weight(1f),
        ) {
            Button(
                onClick = onToggleTakeover,
                shape = CircleShape,
                colors = ButtonDefaults.buttonColors(
                    containerColor = takeoverBg,
                    contentColor = takeoverFg,
                ),
                elevation = ButtonDefaults.buttonElevation(defaultElevation = 2.dp),
                modifier = Modifier
                    .fillMaxWidth()
                    .height(56.dp),
            ) {
                Icon(
                    imageVector = if (humanTakeover) Icons.Rounded.SmartToy else Icons.Rounded.RecordVoiceOver,
                    contentDescription = null,
                    modifier = Modifier.size(21.dp),
                )
                Spacer(modifier = Modifier.width(8.dp))
                Text(
                    text = if (humanTakeover) "交回 AI 继续聊" else "我来接管",
                    style = MaterialTheme.typography.titleSmall,
                    fontWeight = FontWeight.SemiBold,
                )
            }
            Text(
                text = if (humanTakeover) "点击让 AI 接手" else "随时真身接话",
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }

        // 右键：挂断电话
        Column(
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(5.dp),
        ) {
            Surface(
                shape = CircleShape,
                color = MaterialTheme.colorScheme.error,
                shadowElevation = 3.dp,
                modifier = Modifier
                    .size(56.dp)
                    .clip(CircleShape)
                    .clickable(onClick = onHangUp),
            ) {
                Box(contentAlignment = Alignment.Center) {
                    Icon(
                        imageVector = Icons.Rounded.CallEnd,
                        contentDescription = "挂断电话",
                        tint = MaterialTheme.colorScheme.onError,
                        modifier = Modifier.size(25.dp),
                    )
                }
            }
            Text(
                text = "挂断",
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.error,
            )
        }
    }
}

@Composable
internal fun PstnCaptionBubble(
    line: PstnCaptionLine,
    contactName: String,
    voiceLabel: String,
) {
    if (line.speaker == PstnCaptionSpeaker.OWNER_WHISPER) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.Center,
        ) {
            Surface(
                shape = CircleShape,
                color = MaterialTheme.colorScheme.tertiaryContainer.copy(alpha = 0.65f),
            ) {
                Text(
                    text = "耳语：${line.text}",
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onTertiaryContainer,
                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 5.dp),
                )
            }
        }
        return
    }

    val isRemote = line.speaker == PstnCaptionSpeaker.REMOTE
    val bubbleShape = if (isRemote) {
        RoundedCornerShape(topStart = 20.dp, topEnd = 20.dp, bottomEnd = 20.dp, bottomStart = 6.dp)
    } else {
        RoundedCornerShape(topStart = 20.dp, topEnd = 20.dp, bottomStart = 20.dp, bottomEnd = 6.dp)
    }
    val containerColor = if (isRemote) {
        MaterialTheme.colorScheme.surfaceContainerHigh
    } else {
        MaterialTheme.colorScheme.primaryContainer
    }
    val labelText = if (isRemote) contactName.ifBlank { "对方" } else "分身 · $voiceLabel"
    val labelColor = if (isRemote) {
        MaterialTheme.colorScheme.onSurfaceVariant
    } else {
        MaterialTheme.colorScheme.onPrimaryContainer.copy(alpha = 0.72f)
    }
    val bodyColor = if (isRemote) {
        MaterialTheme.colorScheme.onSurface
    } else {
        MaterialTheme.colorScheme.onPrimaryContainer
    }

    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = if (isRemote) Arrangement.Start else Arrangement.End,
    ) {
        Surface(
            shape = bubbleShape,
            color = containerColor,
            modifier = Modifier.fillMaxWidth(0.82f),
        ) {
            Column(modifier = Modifier.padding(horizontal = 14.dp, vertical = 10.dp)) {
                Text(
                    text = labelText,
                    style = MaterialTheme.typography.labelSmall,
                    fontWeight = FontWeight.Medium,
                    color = labelColor,
                )
                Spacer(modifier = Modifier.height(3.dp))
                Text(
                    text = line.text,
                    style = MaterialTheme.typography.bodyMedium,
                    color = bodyColor,
                )
            }
        }
    }
}
