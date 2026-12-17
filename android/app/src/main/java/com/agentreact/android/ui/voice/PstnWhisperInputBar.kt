package com.agentreact.android.ui.voice

import android.Manifest
import android.content.pm.PackageManager
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.Send
import androidx.compose.material.icons.rounded.Mic
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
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
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import com.agentreact.android.core.audio.Pcm16kRecorder
import com.agentreact.android.ui.theme.FlInnerShape
import com.agentreact.android.ui.theme.LocalAppFeedback
import kotlinx.coroutines.delay

/**
 * 代打电话耳语提词输入栏：
 * - 支持键盘文字输入与「按住说话」麦克风录音（16kHz PCM → 服务端 SenseVoiceSmall 转写）；
 * - 勾选「立即转达」后，松手转写完成即自动发送给 AI 分身立刻转达；未勾选时自动填入输入框便于确认修改。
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
            appFeedback?.showInfo("已获得麦克风权限，请按住说话按钮录入耳语")
        } else {
            appFeedback?.showError("未授予麦克风权限，无法使用语音耳语输入")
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

    Surface(
        shape = FlInnerShape,
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        border = BorderStroke(
            width = if (isRecording) 1.2.dp else 0.8.dp,
            color = if (isRecording) {
                MaterialTheme.colorScheme.error.copy(alpha = 0.7f)
            } else {
                MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.6f)
            },
        ),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 10.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                modifier = Modifier.fillMaxWidth(),
            ) {
                val hintText = when {
                    isRecording -> if (speakNow) {
                        "正在录音 ${recordSeconds}s · 松手立即转达给分身"
                    } else {
                        "正在录音 ${recordSeconds}s · 松手自动填入文字"
                    }
                    isTranscribing -> "正在识别耳语语音…"
                    else -> "耳语提词（仅分身可见，对方听不到）"
                }
                Text(
                    text = hintText,
                    style = MaterialTheme.typography.labelSmall,
                    fontWeight = if (isRecording || isTranscribing) FontWeight.SemiBold else FontWeight.Normal,
                    color = when {
                        isRecording -> MaterialTheme.colorScheme.error
                        isTranscribing -> MaterialTheme.colorScheme.primary
                        else -> MaterialTheme.colorScheme.onSurfaceVariant
                    },
                    modifier = Modifier.weight(1f),
                )
                FilterChip(
                    selected = speakNow,
                    onClick = onToggleSpeakNow,
                    label = {
                        Text(
                            text = if (speakNow) "立即转达" else "下轮融入",
                            style = MaterialTheme.typography.labelSmall,
                        )
                    },
                )
            }
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                modifier = Modifier.fillMaxWidth(),
            ) {
                OutlinedTextField(
                    value = text,
                    onValueChange = onTextChange,
                    placeholder = { Text("输入耳语，或按住右侧话筒说话") },
                    singleLine = true,
                    enabled = !isRecording && !isTranscribing,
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
                    shape = FlInnerShape,
                    modifier = Modifier.weight(1f),
                )

                // 按住说话麦克风按钮
                Surface(
                    shape = CircleShape,
                    color = when {
                        isRecording -> MaterialTheme.colorScheme.error
                        isTranscribing -> MaterialTheme.colorScheme.primaryContainer
                        else -> MaterialTheme.colorScheme.secondaryContainer
                    },
                    modifier = Modifier
                        .size(44.dp)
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
                                modifier = Modifier.size(18.dp),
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
                                    MaterialTheme.colorScheme.onSecondaryContainer
                                },
                                modifier = Modifier.size(20.dp),
                            )
                        }
                    }
                }

                IconButton(
                    onClick = onSend,
                    enabled = !isSending && !isTranscribing && !isRecording && text.isNotBlank(),
                ) {
                    Icon(
                        imageVector = Icons.AutoMirrored.Rounded.Send,
                        contentDescription = "发送耳语提词",
                        tint = if (!isSending && !isTranscribing && !isRecording && text.isNotBlank()) {
                            MaterialTheme.colorScheme.primary
                        } else {
                            MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.4f)
                        },
                    )
                }
            }
            if (isRecording) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.Center,
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.Mic,
                        contentDescription = null,
                        tint = MaterialTheme.colorScheme.error,
                        modifier = Modifier.size(14.dp),
                    )
                    Spacer(modifier = Modifier.width(4.dp))
                    Text(
                        text = "保持按住说话，松手自动转写（最长 25 秒）",
                        style = MaterialTheme.typography.labelSmall,
                        color = MaterialTheme.colorScheme.error,
                    )
                }
            }
        }
    }
}
