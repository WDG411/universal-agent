package com.agentreact.android.ui.voice

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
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
import androidx.compose.material.icons.rounded.BluetoothAudio
import androidx.compose.material.icons.rounded.CallEnd
import androidx.compose.material.icons.rounded.Dialpad
import androidx.compose.material.icons.rounded.PhoneInTalk
import androidx.compose.material.icons.rounded.RecordVoiceOver
import androidx.compose.material.icons.rounded.SmartToy
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.FilledTonalButton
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
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentreact.android.ui.theme.FlInnerShape
import com.agentreact.android.ui.theme.FlPillShape
import com.agentreact.android.ui.theme.FlStatusPill
import com.agentreact.android.voice.PstnCaptionLine
import com.agentreact.android.voice.PstnMonitorUiState

@Composable
fun PstnCallMonitorOverlay(
    uiState: PstnMonitorUiState,
    voiceLabel: String,
    onToggleTakeover: () -> Unit,
    onSendDtmf: (String) -> Unit,
    onHangUp: () -> Unit,
    onDismissEnded: () -> Unit,
) {
    var showKeypad by remember { mutableStateOf(false) }
    val listState = rememberLazyListState()

    LaunchedEffect(uiState.captions.size, uiState.captions.lastOrNull()?.text?.length) {
        if (uiState.captions.isNotEmpty()) {
            listState.animateScrollToItem(uiState.captions.lastIndex)
        }
    }

    val isEnded = uiState.callPhase == "ended" || uiState.callPhase == "failed"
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
                        containerColor = MaterialTheme.colorScheme.secondaryContainer,
                        contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
                    )
                    Text(
                        text = formattedDuration,
                        style = MaterialTheme.typography.titleMedium,
                        fontWeight = FontWeight.Bold,
                        color = MaterialTheme.colorScheme.primary,
                    )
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
                    containerColor = when (uiState.callPhase) {
                        "human_takeover" -> MaterialTheme.colorScheme.tertiaryContainer
                        "active" -> MaterialTheme.colorScheme.primaryContainer
                        "failed" -> MaterialTheme.colorScheme.errorContainer
                        else -> MaterialTheme.colorScheme.surfaceContainerHigh
                    },
                    contentColor = when (uiState.callPhase) {
                        "human_takeover" -> MaterialTheme.colorScheme.onTertiaryContainer
                        "active" -> MaterialTheme.colorScheme.onPrimaryContainer
                        "failed" -> MaterialTheme.colorScheme.onErrorContainer
                        else -> MaterialTheme.colorScheme.onSurface
                    },
                )

                Surface(
                    shape = FlInnerShape,
                    color = MaterialTheme.colorScheme.surfaceContainerLow,
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Text(
                        text = "任务目标：${uiState.objective}",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
                    )
                }

                if (uiState.driverKind == "bluez_hfp" && !isEnded) {
                    Surface(
                        shape = FlInnerShape,
                        color = MaterialTheme.colorScheme.secondaryContainer.copy(alpha = 0.5f),
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            modifier = Modifier.padding(horizontal = 12.dp, vertical = 7.dp),
                        ) {
                            Icon(
                                imageVector = Icons.Rounded.BluetoothAudio,
                                contentDescription = null,
                                tint = MaterialTheme.colorScheme.primary,
                                modifier = Modifier.size(16.dp),
                            )
                            Spacer(modifier = Modifier.width(8.dp))
                            Text(
                                text = if (uiState.humanTakeover) {
                                    "已切回手机听筒/免提，请直接对手机说话；点「交回 AI」可恢复代聊。"
                                } else {
                                    "蓝牙免提代聊中（音色：$voiceLabel）。看字幕监看，随时点「我来接管」亲口接话。"
                                },
                                style = MaterialTheme.typography.labelSmall,
                                color = MaterialTheme.colorScheme.onSecondaryContainer,
                            )
                        }
                    }
                }
            }

            // 中央：双端实时对话字幕流
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .weight(1f)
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
                            tint = MaterialTheme.colorScheme.primary.copy(alpha = 0.6f),
                            modifier = Modifier.size(36.dp),
                        )
                        Text(
                            text = if (isEnded) {
                                uiState.endReason.ifBlank { "通话已结束，摘要已归档至会话" }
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
                            PstnCaptionBubble(line = line, voiceLabel = voiceLabel)
                        }
                    }
                }
            }

            // 底部：DTMF 键盘 + 控制按钮栏
            Column(
                verticalArrangement = Arrangement.spacedBy(10.dp),
                modifier = Modifier.fillMaxWidth(),
            ) {
                if (!uiState.error.isNullOrBlank()) {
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
                            Icon(Icons.Rounded.Dialpad, contentDescription = "拨号键盘", modifier = Modifier.size(18.dp))
                            Spacer(modifier = Modifier.width(4.dp))
                            Text("键盘")
                        }

                        Button(
                            onClick = onToggleTakeover,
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
    voiceLabel: String,
) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = if (line.isAi) Arrangement.End else Arrangement.Start,
    ) {
        Surface(
            shape = FlInnerShape,
            color = if (line.isAi) {
                MaterialTheme.colorScheme.primaryContainer
            } else {
                MaterialTheme.colorScheme.surfaceContainerHigh
            },
            border = BorderStroke(0.6.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.4f)),
            modifier = Modifier.fillMaxWidth(0.84f),
        ) {
            Column(modifier = Modifier.padding(horizontal = 12.dp, vertical = 9.dp)) {
                Text(
                    text = if (line.isAi) "AI 代打（$voiceLabel）" else "对方",
                    style = MaterialTheme.typography.labelSmall,
                    fontWeight = FontWeight.SemiBold,
                    color = if (line.isAi) {
                        MaterialTheme.colorScheme.onPrimaryContainer.copy(alpha = 0.8f)
                    } else {
                        MaterialTheme.colorScheme.primary
                    },
                )
                Spacer(modifier = Modifier.height(3.dp))
                Text(
                    text = line.text,
                    style = MaterialTheme.typography.bodyMedium,
                    color = if (line.isAi) {
                        MaterialTheme.colorScheme.onPrimaryContainer
                    } else {
                        MaterialTheme.colorScheme.onSurface
                    },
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
