package com.agentreact.android.ui.voice

import android.Manifest
import android.content.pm.PackageManager
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.VolumeOff
import androidx.compose.material.icons.automirrored.rounded.VolumeUp
import androidx.compose.material.icons.rounded.BluetoothAudio
import androidx.compose.material.icons.rounded.CallEnd
import androidx.compose.material.icons.rounded.Dialpad
import androidx.compose.material.icons.rounded.Mic
import androidx.compose.material.icons.rounded.PhoneForwarded
import androidx.compose.material.icons.rounded.PhoneInTalk
import androidx.compose.material.icons.rounded.RecordVoiceOver
import androidx.compose.material.icons.rounded.SmartToy
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import com.agentreact.android.ui.theme.FlInnerShape
import com.agentreact.android.ui.theme.FlPillShape
import com.agentreact.android.ui.theme.FlStatusPill
import com.agentreact.android.ui.theme.LocalAppFeedback
import com.agentreact.android.voice.PstnCaptionLine
import com.agentreact.android.voice.PstnCaptionSpeaker
import com.agentreact.android.voice.PstnMonitorUiState

@Composable
fun PstnCallMonitorOverlay(
    uiState: PstnMonitorUiState,
    voiceLabel: String,
    onToggleTakeover: () -> Unit,
    onToggleMonitorAudio: () -> Unit = {},
    onToggleRemoteControlMode: () -> Unit = {},
    onSendDtmf: (String) -> Unit,
    onSendWhisper: (text: String, speakNow: Boolean) -> Unit,
    onTranscribeWhisper: (pcm16kBytes: ByteArray, speakNow: Boolean, onDraftText: (String) -> Unit) -> Unit = { _, _, _ -> },
    onHangUp: () -> Unit,
    onDismissEnded: () -> Unit,
    onClearError: () -> Unit = {},
) {
    val context = LocalContext.current
    val appFeedback = LocalAppFeedback.current
    val focusManager = LocalFocusManager.current
    var showKeypad by remember { mutableStateOf(false) }
    var whisperText by remember { mutableStateOf("") }
    var whisperSpeakNow by remember { mutableStateOf(false) }
    val listState = rememberLazyListState()

    val remoteTakeoverMicLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.RequestPermission(),
    ) { granted ->
        if (granted) {
            onToggleTakeover()
        } else {
            appFeedback?.showError("未授予麦克风权限，无法开启远程真身接管对讲")
        }
    }

    // 进入通话监看页时清理拨号页号码框残留焦点，防止系统输入法延续数字键盘。
    LaunchedEffect(uiState.activeCallId) {
        focusManager.clearFocus(force = true)
    }

    LaunchedEffect(uiState.error, appFeedback) {
        val err = uiState.error?.trim()
        if (!err.isNullOrEmpty() && appFeedback != null) {
            appFeedback.showError(err)
            onClearError()
        }
    }

    LaunchedEffect(uiState.captions.size, uiState.captions.lastOrNull()?.text?.length) {
        if (uiState.captions.isNotEmpty()) {
            listState.animateScrollToItem(uiState.captions.lastIndex)
        }
    }

    val isEnded = uiState.callPhase == "ended" || uiState.callPhase == "failed"
    val canWhisper = !isEnded && !uiState.humanTakeover && uiState.callPhase == "active"
    val phaseLabel = when (uiState.callPhase) {
        "dialing" -> "正在发起呼叫…"
        "ringing" -> "对方振铃中（AI 静默等待接听）"
        "active" -> "通话中 · AI 克隆音色正在对话"
        "human_takeover" -> "真身接管中 · AI 已静默"
        "failed" -> "呼叫未能接通"
        "ended" -> "通话已结束"
        else -> "准备中…"
    }

    val formattedDuration = remember(uiState.elapsedSeconds) {
        val mins = uiState.elapsedSeconds / 60
        val secs = uiState.elapsedSeconds % 60
        "%02d:%02d".format(mins, secs)
    }

    Surface(
        color = MaterialTheme.colorScheme.background,
        modifier = Modifier.fillMaxSize(),
    ) {
        Column(
            modifier = Modifier
                .fillMaxSize()
                .statusBarsPadding()
                .navigationBarsPadding()
                .imePadding()
                .padding(horizontal = 16.dp, vertical = 14.dp),
            verticalArrangement = Arrangement.SpaceBetween,
        ) {
            // 顶部：驱动模式徽章 + 对方信息 + 状态与计时
            Column(
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(8.dp),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    FlStatusPill(
                        text = if (uiState.driverKind == "bluez_hfp") "蓝牙免提 HFP" else "4G VoLTE 专线",
                        dotColor = MaterialTheme.colorScheme.primary,
                    )
                    Text(
                        text = formattedDuration,
                        style = MaterialTheme.typography.titleMedium,
                        fontWeight = FontWeight.Bold,
                        color = MaterialTheme.colorScheme.primary,
                    )
                }

                if (!isEnded) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        FilterChip(
                            selected = uiState.monitorAudioEnabled,
                            onClick = onToggleMonitorAudio,
                            leadingIcon = {
                                Icon(
                                    imageVector = if (uiState.monitorAudioEnabled) {
                                        Icons.AutoMirrored.Rounded.VolumeUp
                                    } else {
                                        Icons.AutoMirrored.Rounded.VolumeOff
                                    },
                                    contentDescription = if (uiState.monitorAudioEnabled) "关闭实时旁听" else "开启实时旁听",
                                    modifier = Modifier.size(16.dp),
                                )
                            },
                            label = {
                                Text(
                                    text = if (uiState.monitorAudioEnabled) "实时旁听：开" else "实时旁听：关",
                                    style = MaterialTheme.typography.labelSmall,
                                )
                            },
                        )

                        if (uiState.driverKind == "bluez_hfp") {
                            FilterChip(
                                selected = uiState.remoteControlMode,
                                enabled = !uiState.humanTakeover,
                                onClick = onToggleRemoteControlMode,
                                leadingIcon = {
                                    Icon(
                                        imageVector = if (uiState.remoteControlMode) {
                                            Icons.Rounded.PhoneForwarded
                                        } else {
                                            Icons.Rounded.BluetoothAudio
                                        },
                                        contentDescription = null,
                                        modifier = Modifier.size(16.dp),
                                    )
                                },
                                label = {
                                    Text(
                                        text = if (uiState.remoteControlMode) "备用机远程" else "同机蓝牙",
                                        style = MaterialTheme.typography.labelSmall,
                                    )
                                },
                            )
                        }
                    }
                }

                Text(
                    text = uiState.contactName.ifBlank { uiState.phoneNumber },
                    style = MaterialTheme.typography.headlineSmall,
                    fontWeight = FontWeight.Bold,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                if (uiState.contactName.isNotBlank()) {
                    Text(
                        text = uiState.phoneNumber,
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }

                FlStatusPill(
                    text = phaseLabel,
                    dotColor = when (uiState.callPhase) {
                        "human_takeover" -> MaterialTheme.colorScheme.tertiary
                        "active" -> MaterialTheme.colorScheme.primary
                        "failed" -> MaterialTheme.colorScheme.error
                        else -> MaterialTheme.colorScheme.onSurfaceVariant
                    },
                )

                if (uiState.objective.isNotBlank()) {
                    Surface(
                        shape = FlInnerShape,
                        color = MaterialTheme.colorScheme.surfaceContainerLow,
                        border = BorderStroke(0.8.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.55f)),
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Text(
                            text = "任务：${uiState.objective}",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
                        )
                    }
                }

                if (uiState.humanTakeover && !isEnded) {
                    val isRemoteTalk = uiState.remoteControlMode || uiState.driverKind != "bluez_hfp"
                    Surface(
                        shape = FlInnerShape,
                        color = MaterialTheme.colorScheme.tertiaryContainer,
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Row(
                            modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            Icon(
                                imageVector = if (isRemoteTalk) Icons.Rounded.Mic else Icons.Rounded.BluetoothAudio,
                                contentDescription = null,
                                tint = MaterialTheme.colorScheme.onTertiaryContainer,
                                modifier = Modifier.size(18.dp),
                            )
                            Text(
                                text = if (isRemoteTalk) {
                                    "远程真身接管中 · 备用机蓝牙不断连，已开启本机麦克风实时对讲。"
                                } else {
                                    "已释放蓝牙音频到本机听筒，请直接对着手机讲话。"
                                },
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onTertiaryContainer,
                            )
                        }
                    }
                }

                if (isEnded && uiState.endReason.isNotBlank()) {
                    Surface(
                        shape = FlInnerShape,
                        color = if (uiState.callPhase == "failed") {
                            MaterialTheme.colorScheme.errorContainer
                        } else {
                            MaterialTheme.colorScheme.secondaryContainer
                        },
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Text(
                            text = uiState.endReason,
                            style = MaterialTheme.typography.bodySmall,
                            color = if (uiState.callPhase == "failed") {
                                MaterialTheme.colorScheme.onErrorContainer
                            } else {
                                MaterialTheme.colorScheme.onSecondaryContainer
                            },
                            textAlign = TextAlign.Center,
                            modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
                        )
                    }
                }
            }

            // 中部：实时三方对话字幕流（含机主耳语提示）
            Box(
                modifier = Modifier
                    .weight(1f)
                    .fillMaxWidth()
                    .padding(vertical = 10.dp),
            ) {
                if (uiState.captions.isEmpty()) {
                    Column(
                        modifier = Modifier.align(Alignment.Center),
                        horizontalAlignment = Alignment.CenterHorizontally,
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.PhoneInTalk,
                            contentDescription = null,
                            tint = MaterialTheme.colorScheme.primary.copy(alpha = 0.55f),
                            modifier = Modifier.size(36.dp),
                        )
                        Text(
                            text = if (isEnded) {
                                "本次通话暂无语音字幕记录"
                            } else {
                                "等待对方接听，接通后将在此实时显示双方对话字幕…"
                            },
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            textAlign = TextAlign.Center,
                        )
                    }
                } else {
                    LazyColumn(
                        state = listState,
                        modifier = Modifier.fillMaxSize(),
                        contentPadding = PaddingValues(vertical = 8.dp),
                        verticalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        items(uiState.captions, key = { it.id }) { line ->
                            PstnCaptionBubble(
                                line = line,
                                contactName = uiState.contactName,
                                voiceLabel = voiceLabel,
                            )
                        }
                    }
                }
            }

            // 底部：耳语提词 + DTMF 键盘 + 控制按钮栏
            Column(
                verticalArrangement = Arrangement.spacedBy(10.dp),
                modifier = Modifier.fillMaxWidth(),
            ) {
                if (appFeedback == null && !uiState.error.isNullOrBlank()) {
                    Surface(
                        shape = FlInnerShape,
                        color = MaterialTheme.colorScheme.errorContainer,
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Text(
                            text = uiState.error,
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onErrorContainer,
                            modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
                        )
                    }
                }

                if (canWhisper) {
                    PstnWhisperInputBar(
                        text = whisperText,
                        speakNow = whisperSpeakNow,
                        isSending = uiState.isSendingWhisper,
                        isTranscribing = uiState.isTranscribingWhisper,
                        onTextChange = { whisperText = it },
                        onToggleSpeakNow = { whisperSpeakNow = !whisperSpeakNow },
                        onSend = {
                            val trimmed = whisperText.trim()
                            if (trimmed.isNotEmpty()) {
                                onSendWhisper(trimmed, whisperSpeakNow)
                                whisperText = ""
                            }
                        },
                        onVoiceWhisperCaptured = { pcmBytes, immediate ->
                            onTranscribeWhisper(pcmBytes, immediate) { recognized ->
                                whisperText = if (whisperText.isBlank()) {
                                    recognized
                                } else {
                                    "$whisperText $recognized"
                                }
                            }
                        },
                    )
                }

                if (showKeypad && !isEnded) {
                    PstnDtmfKeypad(
                        history = uiState.dtmfHistory,
                        onDigitClick = onSendDtmf,
                    )
                }

                if (isEnded) {
                    Button(
                        onClick = onDismissEnded,
                        shape = FlPillShape,
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(50.dp),
                    ) {
                        Text("返回对话查看通话归档", style = MaterialTheme.typography.labelLarge)
                    }
                } else {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        OutlinedButton(
                            onClick = { showKeypad = !showKeypad },
                            shape = FlPillShape,
                            modifier = Modifier.height(52.dp),
                        ) {
                            Icon(Icons.Rounded.Dialpad, contentDescription = "语音导航拨号盘", modifier = Modifier.size(18.dp))
                            Spacer(modifier = Modifier.width(4.dp))
                            Text("拨号盘")
                        }

                        Button(
                            onClick = {
                                val needsMic = !uiState.humanTakeover &&
                                    (uiState.remoteControlMode || uiState.driverKind != "bluez_hfp")
                                if (needsMic) {
                                    val granted = ContextCompat.checkSelfPermission(
                                        context,
                                        Manifest.permission.RECORD_AUDIO,
                                    ) == PackageManager.PERMISSION_GRANTED
                                    if (!granted) {
                                        remoteTakeoverMicLauncher.launch(Manifest.permission.RECORD_AUDIO)
                                        return@Button
                                    }
                                }
                                onToggleTakeover()
                            },
                            shape = FlPillShape,
                            colors = if (uiState.humanTakeover) {
                                ButtonDefaults.buttonColors(
                                    containerColor = MaterialTheme.colorScheme.tertiary,
                                    contentColor = MaterialTheme.colorScheme.onTertiary,
                                )
                            } else {
                                ButtonDefaults.buttonColors(
                                    containerColor = MaterialTheme.colorScheme.primary,
                                    contentColor = MaterialTheme.colorScheme.onPrimary,
                                )
                            },
                            modifier = Modifier
                                .weight(1f)
                                .height(52.dp),
                        ) {
                            Icon(
                                imageVector = if (uiState.humanTakeover) Icons.Rounded.SmartToy else Icons.Rounded.RecordVoiceOver,
                                contentDescription = null,
                                modifier = Modifier.size(20.dp),
                            )
                            Spacer(modifier = Modifier.width(8.dp))
                            Text(
                                text = if (uiState.humanTakeover) "交回 AI 继续聊" else "我来接管",
                                style = MaterialTheme.typography.titleSmall,
                                fontWeight = FontWeight.Bold,
                            )
                        }

                        Surface(
                            shape = CircleShape,
                            color = MaterialTheme.colorScheme.error,
                            modifier = Modifier.size(52.dp),
                            onClick = onHangUp,
                        ) {
                            Box(contentAlignment = Alignment.Center) {
                                Icon(
                                    imageVector = Icons.Rounded.CallEnd,
                                    contentDescription = "挂断电话",
                                    tint = MaterialTheme.colorScheme.onError,
                                    modifier = Modifier.size(24.dp),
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
private fun PstnCaptionBubble(
    line: PstnCaptionLine,
    contactName: String,
    voiceLabel: String,
) {
    val arrangement = when (line.speaker) {
        PstnCaptionSpeaker.REMOTE -> Arrangement.Start
        PstnCaptionSpeaker.AI, PstnCaptionSpeaker.OWNER_WHISPER -> Arrangement.End
    }
    val containerColor = when (line.speaker) {
        PstnCaptionSpeaker.REMOTE -> MaterialTheme.colorScheme.surfaceContainerHigh
        PstnCaptionSpeaker.AI -> MaterialTheme.colorScheme.primaryContainer
        PstnCaptionSpeaker.OWNER_WHISPER -> MaterialTheme.colorScheme.tertiaryContainer.copy(alpha = 0.78f)
    }
    val labelText = when (line.speaker) {
        PstnCaptionSpeaker.REMOTE -> contactName.ifBlank { "对方" }
        PstnCaptionSpeaker.AI -> "我（分身 · $voiceLabel）"
        PstnCaptionSpeaker.OWNER_WHISPER -> "机主耳语提词"
    }
    val labelColor = when (line.speaker) {
        PstnCaptionSpeaker.REMOTE -> MaterialTheme.colorScheme.primary
        PstnCaptionSpeaker.AI -> MaterialTheme.colorScheme.onPrimaryContainer.copy(alpha = 0.8f)
        PstnCaptionSpeaker.OWNER_WHISPER -> MaterialTheme.colorScheme.onTertiaryContainer.copy(alpha = 0.85f)
    }
    val bodyColor = when (line.speaker) {
        PstnCaptionSpeaker.REMOTE -> MaterialTheme.colorScheme.onSurface
        PstnCaptionSpeaker.AI -> MaterialTheme.colorScheme.onPrimaryContainer
        PstnCaptionSpeaker.OWNER_WHISPER -> MaterialTheme.colorScheme.onTertiaryContainer
    }

    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = arrangement,
    ) {
        Surface(
            shape = FlInnerShape,
            color = containerColor,
            border = BorderStroke(0.6.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.4f)),
            modifier = Modifier.fillMaxWidth(0.84f),
        ) {
            Column(modifier = Modifier.padding(horizontal = 12.dp, vertical = 9.dp)) {
                Text(
                    text = labelText,
                    style = MaterialTheme.typography.labelSmall,
                    fontWeight = FontWeight.SemiBold,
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

@Composable
private fun PstnDtmfKeypad(
    history: List<String>,
    onDigitClick: (String) -> Unit,
) {
    val rows = listOf(
        listOf("1", "2", "3"),
        listOf("4", "5", "6"),
        listOf("7", "8", "9"),
        listOf("*", "0", "#"),
    )
    Surface(
        shape = FlInnerShape,
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(
            modifier = Modifier.padding(10.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Text(
                text = "语音导航按键（DTMF）",
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            if (history.isNotEmpty()) {
                Text(
                    text = "已发送按键：${history.joinToString(" ")}",
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.primary,
                )
            }
            rows.forEach { row ->
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    row.forEach { digit ->
                        FilledTonalButton(
                            onClick = { onDigitClick(digit) },
                            shape = FlInnerShape,
                            contentPadding = PaddingValues(vertical = 8.dp),
                            modifier = Modifier.weight(1f),
                        ) {
                            Text(
                                text = digit,
                                style = MaterialTheme.typography.titleMedium,
                                fontWeight = FontWeight.Bold,
                            )
                        }
                    }
                }
            }
        }
    }
}
