package com.agentreact.android.ui.voice

import android.Manifest
import android.content.pm.PackageManager
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Mic
import androidx.compose.material.icons.rounded.PhoneInTalk
import androidx.compose.material3.Button
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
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
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.scale
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import com.agentreact.android.ui.theme.AppMonoTypography
import com.agentreact.android.ui.theme.FlPillShape
import com.agentreact.android.ui.theme.LocalAppFeedback
import com.agentreact.android.voice.PstnMonitorUiState

@Composable
fun PstnCallMonitorOverlay(
    uiState: PstnMonitorUiState,
    voiceLabel: String,
    onToggleTakeover: () -> Unit,
    onToggleMonitorAudio: () -> Unit = {},
    onSendWhisper: (text: String, speakNow: Boolean) -> Unit,
    onTranscribeWhisper: (pcm16kBytes: ByteArray, speakNow: Boolean, onDraftText: (String) -> Unit) -> Unit = { _, _, _ -> },
    onHangUp: () -> Unit,
    onDismissEnded: () -> Unit,
    onClearError: () -> Unit = {},
) {
    val context = LocalContext.current
    val appFeedback = LocalAppFeedback.current
    val focusManager = LocalFocusManager.current
    var whisperText by remember { mutableStateOf("") }
    var whisperSpeakNow by remember { mutableStateOf(false) }
    val listState = rememberLazyListState()

    val takeoverMicLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.RequestPermission(),
    ) { granted ->
        if (granted) {
            onToggleTakeover()
        } else {
            appFeedback?.showError("未授予麦克风权限，无法开启人工接管对讲")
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
    val isConnecting = uiState.callPhase == "dialing" || uiState.callPhase == "ringing"
    val canWhisper = !isEnded && !uiState.humanTakeover && uiState.callPhase == "active"

    val statusDotColor by animateColorAsState(
        targetValue = when (uiState.callPhase) {
            "human_takeover" -> MaterialTheme.colorScheme.tertiary
            "active" -> MaterialTheme.colorScheme.primary
            "failed" -> MaterialTheme.colorScheme.error
            "dialing", "ringing" -> MaterialTheme.colorScheme.secondary
            else -> MaterialTheme.colorScheme.onSurfaceVariant
        },
        animationSpec = tween(220),
        label = "pstn_status_dot",
    )

    val phaseShortLabel = when (uiState.callPhase) {
        "dialing" -> "正在呼出"
        "ringing" -> "等待接听"
        "active" -> "AI 通话中"
        "human_takeover" -> "人工接管中"
        "failed" -> "未接通"
        "ended" -> "通话结束"
        else -> "准备中"
    }

    val formattedDuration = remember(uiState.elapsedSeconds) {
        val mins = uiState.elapsedSeconds / 60
        val secs = uiState.elapsedSeconds % 60
        "%02d:%02d".format(mins, secs)
    }

    val displayName = uiState.contactName.ifBlank { uiState.phoneNumber.ifBlank { "未知号码" } }
    val avatarInitial = remember(displayName) {
        displayName.trim().firstOrNull()?.uppercaseChar()?.toString() ?: "?"
    }

    val infiniteTransition = rememberInfiniteTransition(label = "pstn_call_pulse")
    val pulseScale by infiniteTransition.animateFloat(
        initialValue = 1.0f,
        targetValue = if (!isEnded) 1.16f else 1.0f,
        animationSpec = infiniteRepeatable(
            animation = tween(1_500, easing = FastOutSlowInEasing),
            repeatMode = RepeatMode.Reverse,
        ),
        label = "pstn_avatar_ring",
    )

    val glowColor = statusDotColor.copy(alpha = if (isEnded) 0.05f else 0.14f)
    val bgColor = MaterialTheme.colorScheme.background

    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(bgColor)
            .background(
                Brush.verticalGradient(
                    0.0f to glowColor,
                    0.34f to bgColor,
                    1.0f to bgColor,
                ),
            ),
    ) {
        Column(
            modifier = Modifier
                .fillMaxSize()
                .statusBarsPadding()
                .navigationBarsPadding()
                .imePadding()
                .padding(horizontal = 20.dp, vertical = 12.dp),
            verticalArrangement = Arrangement.SpaceBetween,
        ) {
            // 1. 极简顶部单行栏：状态呼吸胶囊 + 通话计时
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Surface(
                    shape = CircleShape,
                    color = MaterialTheme.colorScheme.surfaceContainerHigh.copy(alpha = 0.78f),
                    border = BorderStroke(0.6.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.38f)),
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 11.dp, vertical = 6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(7.dp),
                    ) {
                        Box(
                            modifier = Modifier
                                .size(8.dp)
                                .scale(if (isConnecting) pulseScale else 1f)
                                .clip(CircleShape)
                                .background(statusDotColor),
                        )
                        Text(
                            text = phaseShortLabel,
                            style = MaterialTheme.typography.labelMedium,
                            fontWeight = FontWeight.SemiBold,
                            color = MaterialTheme.colorScheme.onSurface,
                        )
                    }
                }

                Text(
                    text = formattedDuration,
                    style = AppMonoTypography.monoMedium,
                    fontWeight = FontWeight.SemiBold,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }

            // 2. 居中 Hero 身份区
            Column(
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(6.dp),
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(top = 14.dp, bottom = 6.dp),
            ) {
                Box(
                    contentAlignment = Alignment.Center,
                    modifier = Modifier.size(72.dp),
                ) {
                    if (!isEnded) {
                        Box(
                            modifier = Modifier
                                .size(66.dp)
                                .scale(pulseScale)
                                .clip(CircleShape)
                                .background(statusDotColor.copy(alpha = 0.14f)),
                        )
                    }
                    Surface(
                        shape = CircleShape,
                        color = MaterialTheme.colorScheme.primaryContainer,
                        shadowElevation = 2.dp,
                        modifier = Modifier.size(56.dp),
                    ) {
                        Box(contentAlignment = Alignment.Center) {
                            Text(
                                text = avatarInitial,
                                style = MaterialTheme.typography.headlineSmall,
                                fontWeight = FontWeight.Bold,
                                color = MaterialTheme.colorScheme.onPrimaryContainer,
                            )
                        }
                    }
                }

                Text(
                    text = displayName,
                    style = MaterialTheme.typography.headlineSmall,
                    fontWeight = FontWeight.SemiBold,
                    color = MaterialTheme.colorScheme.onSurface,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )

                if (uiState.contactName.isNotBlank() && uiState.phoneNumber.isNotBlank()) {
                    Text(
                        text = uiState.phoneNumber,
                        style = AppMonoTypography.monoSmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }

                if (uiState.objective.isNotBlank()) {
                    Surface(
                        shape = CircleShape,
                        color = MaterialTheme.colorScheme.surfaceContainerLow.copy(alpha = 0.85f),
                        modifier = Modifier.padding(top = 2.dp),
                    ) {
                        Text(
                            text = uiState.objective,
                            style = MaterialTheme.typography.labelMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.padding(horizontal = 14.dp, vertical = 5.dp),
                        )
                    }
                }

                if (uiState.humanTakeover && !isEnded) {
                    Surface(
                        shape = CircleShape,
                        color = MaterialTheme.colorScheme.tertiaryContainer.copy(alpha = 0.85f),
                        modifier = Modifier.padding(top = 4.dp),
                    ) {
                        Row(
                            modifier = Modifier.padding(horizontal = 12.dp, vertical = 5.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            Icon(
                                imageVector = Icons.Rounded.Mic,
                                contentDescription = null,
                                tint = MaterialTheme.colorScheme.onTertiaryContainer,
                                modifier = Modifier.size(14.dp),
                            )
                            Text(
                                text = "麦克风已开启 · 请直接讲话",
                                style = MaterialTheme.typography.labelSmall,
                                fontWeight = FontWeight.Medium,
                                color = MaterialTheme.colorScheme.onTertiaryContainer,
                            )
                        }
                    }
                }

                if (isEnded && uiState.endReason.isNotBlank()) {
                    Surface(
                        shape = CircleShape,
                        color = if (uiState.callPhase == "failed") {
                            MaterialTheme.colorScheme.errorContainer
                        } else {
                            MaterialTheme.colorScheme.surfaceContainerHigh
                        },
                        modifier = Modifier.padding(top = 4.dp),
                    ) {
                        Text(
                            text = uiState.endReason,
                            style = MaterialTheme.typography.labelMedium,
                            color = if (uiState.callPhase == "failed") {
                                MaterialTheme.colorScheme.onErrorContainer
                            } else {
                                MaterialTheme.colorScheme.onSurfaceVariant
                            },
                            textAlign = TextAlign.Center,
                            modifier = Modifier.padding(horizontal = 14.dp, vertical = 6.dp),
                        )
                    }
                }
            }

            // 3. 中部：通透的实时双端字幕流
            Box(
                modifier = Modifier
                    .weight(1f)
                    .fillMaxWidth()
                    .padding(vertical = 8.dp),
            ) {
                if (uiState.captions.isEmpty()) {
                    Column(
                        modifier = Modifier.align(Alignment.Center),
                        horizontalAlignment = Alignment.CenterHorizontally,
                        verticalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        Surface(
                            shape = CircleShape,
                            color = MaterialTheme.colorScheme.surfaceContainerHigh.copy(alpha = 0.72f),
                            modifier = Modifier.size(56.dp),
                        ) {
                            Box(contentAlignment = Alignment.Center) {
                                Icon(
                                    imageVector = Icons.Rounded.PhoneInTalk,
                                    contentDescription = null,
                                    tint = statusDotColor.copy(alpha = 0.75f),
                                    modifier = Modifier.size(26.dp),
                                )
                            }
                        }
                        Text(
                            text = if (isEnded) {
                                "本次通话暂无对话字幕"
                            } else {
                                "接通后将实时显示双方字幕"
                            },
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.8f),
                            textAlign = TextAlign.Center,
                        )
                    }
                } else {
                    LazyColumn(
                        state = listState,
                        modifier = Modifier.fillMaxSize(),
                        contentPadding = PaddingValues(vertical = 6.dp),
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

            // 4. 底部：悬浮胶囊耳语输入条 + 黄金三键对称操控 Dock（无拨号盘）
            Column(
                verticalArrangement = Arrangement.spacedBy(14.dp),
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(bottom = 4.dp),
            ) {
                if (appFeedback == null && !uiState.error.isNullOrBlank()) {
                    Surface(
                        shape = RoundedCornerShape(16.dp),
                        color = MaterialTheme.colorScheme.errorContainer,
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Text(
                            text = uiState.error,
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onErrorContainer,
                            modifier = Modifier.padding(horizontal = 14.dp, vertical = 9.dp),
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

                if (isEnded) {
                    Button(
                        onClick = onDismissEnded,
                        shape = FlPillShape,
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(54.dp),
                    ) {
                        Text(
                            text = "返回对话查看通话归档",
                            style = MaterialTheme.typography.titleSmall,
                            fontWeight = FontWeight.SemiBold,
                        )
                    }
                } else {
                    PstnCallControlDock(
                        monitorAudioEnabled = uiState.monitorAudioEnabled,
                        humanTakeover = uiState.humanTakeover,
                        onToggleMonitorAudio = onToggleMonitorAudio,
                        onToggleTakeover = {
                            if (!uiState.humanTakeover) {
                                val granted = ContextCompat.checkSelfPermission(
                                    context,
                                    Manifest.permission.RECORD_AUDIO,
                                ) == PackageManager.PERMISSION_GRANTED
                                if (!granted) {
                                    takeoverMicLauncher.launch(Manifest.permission.RECORD_AUDIO)
                                    return@PstnCallControlDock
                                }
                            }
                            onToggleTakeover()
                        },
                        onHangUp = onHangUp,
                    )
                }
            }
        }
    }
}
