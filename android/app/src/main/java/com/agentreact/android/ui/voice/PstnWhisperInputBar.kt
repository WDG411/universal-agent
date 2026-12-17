package com.agentreact.android.ui.voice

import android.Manifest
import android.content.pm.PackageManager
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.Send
import androidx.compose.material.icons.rounded.Mic
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import com.agentreact.android.core.audio.Pcm16kRecorder
import com.agentreact.android.ui.theme.LocalAppFeedback
import kotlinx.coroutines.delay

/**
 * 现代单行悬浮胶囊耳语输入条：
 * - 左侧紧凑药丸一键切换「下轮 / 立即」；
 * - 中间无边框纯净输入区；
 * - 右侧集成「按住说话」（16kHz PCM → SenseVoiceSmall 转写）与发送按钮。
 */
@Composable
internal fun PstnWhisperInputBar(
    text: String,
    speakNow: Boolean,
    isSending: Boolean,
    isTranscribing: Boolean,
    onTextChange: (String) -> Unit,
    onToggleSpeakNow: () -> Unit,
    onSend: () -> Unit,
    onVoiceWhisperCaptured: (pcm16kBytes: ByteArray, speakNow: Boolean) -> Unit,
) {
    val context = LocalContext.current
    val appFeedback = LocalAppFeedback.current
    val recorder = remember(context) { Pcm16kRecorder(context.applicationContext) }
    var isRecording by remember { mutableStateOf(false) }
    var recordSeconds by remember { mutableIntStateOf(0) }

    val latestSpeakNow by rememberUpdatedState(speakNow)
    val latestBusy by rememberUpdatedState(isSending || isTranscribing)
    val latestOnCaptured by rememberUpdatedState(onVoiceWhisperCaptured)

    val micPermissionLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.RequestPermission(),
    ) { granted ->
        if (granted) {
            appFeedback?.showInfo("已获得麦克风权限，请按住话筒录入耳语")
        } else {
            appFeedback?.showError("未授予麦克风权限，无法使用语音耳语")
        }
    }

    LaunchedEffect(isRecording) {
        if (!isRecording) {
            recordSeconds = 0
            return@LaunchedEffect
        }
        recordSeconds = 0
        while (isRecording && recordSeconds < 25) {
            delay(1_000L)
            recordSeconds += 1
        }
    }

    DisposableEffect(recorder) {
        onDispose {
            recorder.cancel()
        }
    }

    val modePillBg by animateColorAsState(
        targetValue = if (speakNow) {
            MaterialTheme.colorScheme.primary
        } else {
            MaterialTheme.colorScheme.surfaceContainerHighest
        },
        animationSpec = tween(160),
        label = "whisper_mode_bg",
    )
    val modePillFg by animateColorAsState(
        targetValue = if (speakNow) {
            MaterialTheme.colorScheme.onPrimary
        } else {
            MaterialTheme.colorScheme.onSurfaceVariant
        },
        animationSpec = tween(160),
        label = "whisper_mode_fg",
    )

    Column(
        modifier = Modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        AnimatedVisibility(
            visible = isRecording || isTranscribing,
            enter = fadeIn(tween(150)),
            exit = fadeOut(tween(150)),
        ) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.Center,
            ) {
                Icon(
                    imageVector = Icons.Rounded.Mic,
                    contentDescription = null,
                    tint = if (isRecording) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.primary,
                    modifier = Modifier.size(14.dp),
                )
                Spacer(modifier = Modifier.width(5.dp))
                Text(
                    text = if (isRecording) {
                        if (speakNow) {
                            "正在录音 ${recordSeconds}s · 松手立即转达给分身"
                        } else {
                            "正在录音 ${recordSeconds}s · 松手转写填入"
                        }
                    } else {
                        "正在识别耳语语音…"
                    },
                    style = MaterialTheme.typography.labelSmall,
                    fontWeight = FontWeight.Medium,
                    color = if (isRecording) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.primary,
                )
            }
        }

        Surface(
            shape = RoundedCornerShape(28.dp),
            color = MaterialTheme.colorScheme.surfaceContainerHigh.copy(alpha = 0.88f),
            border = BorderStroke(
                width = if (isRecording) 1.2.dp else 0.8.dp,
                color = if (isRecording) {
                    MaterialTheme.colorScheme.error.copy(alpha = 0.72f)
                } else {
                    MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.48f)
                },
            ),
            modifier = Modifier.fillMaxWidth(),
        ) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 50.dp)
                    .padding(start = 8.dp, end = 6.dp, top = 5.dp, bottom = 5.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                // 左侧紧凑模式药丸：下轮融入 / 立即转达
                Surface(
                    shape = CircleShape,
                    color = modePillBg,
                    modifier = Modifier
                        .clip(CircleShape)
                        .clickable(onClick = onToggleSpeakNow),
                ) {
                    Text(
                        text = if (speakNow) "立即" else "下轮",
                        style = MaterialTheme.typography.labelSmall,
                        fontWeight = FontWeight.SemiBold,
                        color = modePillFg,
                        modifier = Modifier.padding(horizontal = 10.dp, vertical = 6.dp),
                    )
                }

                // 中间无边框纯净输入区
                Box(
                    modifier = Modifier
                        .weight(1f)
                        .padding(vertical = 4.dp),
                    contentAlignment = Alignment.CenterStart,
                ) {
                    if (text.isEmpty()) {
                        Text(
                            text = if (isRecording) "请直接说出要悄悄告诉分身的话…" else "悄悄提醒分身，或按住话筒说",
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.72f),
                            maxLines = 1,
                        )
                    }
                    BasicTextField(
                        value = text,
                        onValueChange = onTextChange,
                        enabled = !isRecording && !isTranscribing,
                        singleLine = true,
                        textStyle = MaterialTheme.typography.bodyMedium.copy(
                            color = MaterialTheme.colorScheme.onSurface,
                        ),
                        cursorBrush = SolidColor(MaterialTheme.colorScheme.primary),
                        keyboardOptions = KeyboardOptions(
                            keyboardType = KeyboardType.Text,
                            imeAction = ImeAction.Send,
                        ),
                        keyboardActions = KeyboardActions(
                            onSend = {
                                if (!isSending && !isTranscribing && text.isNotBlank()) {
                                    onSend()
                                }
                            },
                        ),
                        modifier = Modifier.fillMaxWidth(),
                    )
                }

                // 按住说话麦克风圆键
                Surface(
                    shape = CircleShape,
                    color = when {
                        isRecording -> MaterialTheme.colorScheme.error
                        isTranscribing -> MaterialTheme.colorScheme.primaryContainer
                        else -> MaterialTheme.colorScheme.surfaceContainerHighest
                    },
                    modifier = Modifier
                        .size(38.dp)
                        .pointerInput(Unit) {
                            detectTapGestures(
                                onPress = {
                                    if (latestBusy) return@detectTapGestures
                                    val granted = ContextCompat.checkSelfPermission(
                                        context,
                                        Manifest.permission.RECORD_AUDIO,
                                    ) == PackageManager.PERMISSION_GRANTED
                                    if (!granted) {
                                        micPermissionLauncher.launch(Manifest.permission.RECORD_AUDIO)
                                        return@detectTapGestures
                                    }
                                    val started = recorder.start()
                                    if (started.isFailure) {
                                        appFeedback?.showError(
                                            started.exceptionOrNull()?.message ?: "无法启动录音",
                                        )
                                        return@detectTapGestures
                                    }
                                    isRecording = true
                                    val released = try {
                                        tryAwaitRelease()
                                    } finally {
                                        isRecording = false
                                    }
                                    if (released) {
                                        val pcm = recorder.stop()
                                        if (pcm.size < Pcm16kRecorder.MIN_VALID_BYTES) {
                                            appFeedback?.showInfo("按住说话时间太短，请重试")
                                        } else {
                                            latestOnCaptured(pcm, latestSpeakNow)
                                        }
                                    } else {
                                        recorder.cancel()
                                    }
                                },
                            )
                        },
                ) {
                    Box(contentAlignment = Alignment.Center) {
                        if (isTranscribing) {
                            CircularProgressIndicator(
                                modifier = Modifier.size(16.dp),
                                strokeWidth = 2.dp,
                                color = MaterialTheme.colorScheme.onPrimaryContainer,
                            )
                        } else {
                            Icon(
                                imageVector = Icons.Rounded.Mic,
                                contentDescription = "按住说话录入耳语",
                                tint = if (isRecording) {
                                    MaterialTheme.colorScheme.onError
                                } else {
                                    MaterialTheme.colorScheme.onSurfaceVariant
                                },
                                modifier = Modifier.size(19.dp),
                            )
                        }
                    }
                }

                // 有文字时显示圆形发送主按钮
                val canSend = !isSending && !isTranscribing && !isRecording && text.isNotBlank()
                if (text.isNotBlank()) {
                    Surface(
                        shape = CircleShape,
                        color = if (canSend) {
                            MaterialTheme.colorScheme.primary
                        } else {
                            MaterialTheme.colorScheme.surfaceContainerHighest
                        },
                        modifier = Modifier
                            .size(38.dp)
                            .clip(CircleShape)
                            .clickable(enabled = canSend, onClick = onSend),
                    ) {
                        Box(contentAlignment = Alignment.Center) {
                            Icon(
                                imageVector = Icons.AutoMirrored.Rounded.Send,
                                contentDescription = "发送耳语提词",
                                tint = if (canSend) {
                                    MaterialTheme.colorScheme.onPrimary
                                } else {
                                    MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.45f)
                                },
                                modifier = Modifier.size(18.dp),
                            )
                        }
                    }
                }
            }
        }
    }
}
