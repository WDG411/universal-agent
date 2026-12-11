package com.agentreact.android.ui.voice

import android.Manifest
import android.content.pm.PackageManager
import android.os.Build
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.animateContentSize
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.VolumeUp
import androidx.compose.material.icons.rounded.BluetoothAudio
import androidx.compose.material.icons.rounded.CallEnd
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.GraphicEq
import androidx.compose.material.icons.rounded.Hearing
import androidx.compose.material.icons.rounded.KeyboardArrowDown
import androidx.compose.material.icons.rounded.KeyboardArrowUp
import androidx.compose.material.icons.rounded.Mic
import androidx.compose.material.icons.rounded.MicOff
import androidx.compose.material.icons.rounded.Stop
import androidx.compose.material3.Checkbox
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledIconButton
import androidx.compose.material3.FilledTonalIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButtonDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalContext
import androidx.core.content.ContextCompat
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentreact.android.core.audio.AudioRoute
import com.agentreact.android.core.network.KnowledgeBaseItem
import com.agentreact.android.core.network.VoiceConfiguration
import com.agentreact.android.ui.theme.FlPillShape
import com.agentreact.android.ui.theme.FlStatusBadge
import com.agentreact.android.ui.theme.FlStatusPill
import com.agentreact.android.voice.CallVisualState
import com.agentreact.android.voice.CaptionRole
import com.agentreact.android.voice.VoiceCallUiState
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.StateFlow

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun VoiceCallScreen(
    uiState: VoiceCallUiState,
    amplitudeFlow: StateFlow<Float>,
    voiceLabel: String,
    voiceConfig: VoiceConfiguration?,
    selectedVoiceId: String,
    selectedVoiceIsSystem: Boolean,
    downloadedVoiceIds: Set<String>,
    knowledgeBases: List<KnowledgeBaseItem>,
    mountedKbIds: Set<String>,
    onSelectVoice: (voiceId: String, isSystem: Boolean) -> Unit,
    onToggleKb: (kbId: String) -> Unit,
    onClearKbs: () -> Unit,
    onToggleMute: () -> Unit,
    onCycleAudioRoute: (allowBluetooth: Boolean) -> Unit,
    onManualInterrupt: () -> Unit,
    onHangUp: () -> Unit,
) {
    val context = LocalContext.current
    val bluetoothPermissionLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.RequestPermission(),
    ) { granted ->
        onCycleAudioRoute(granted)
    }
    val handleAudioRouteClick: () -> Unit = {
        val switchingToBluetooth = uiState.audioRoute == AudioRoute.EARPIECE
        if (switchingToBluetooth && Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            val granted = ContextCompat.checkSelfPermission(
                context,
                Manifest.permission.BLUETOOTH_CONNECT,
            ) == PackageManager.PERMISSION_GRANTED
            if (granted) {
                onCycleAudioRoute(true)
            } else {
                bluetoothPermissionLauncher.launch(Manifest.permission.BLUETOOTH_CONNECT)
            }
        } else {
            onCycleAudioRoute(true)
        }
    }
    var captionsExpanded by remember { mutableStateOf(false) }
    var showVoiceSheet by remember { mutableStateOf(false) }
    var showKbSheet by remember { mutableStateOf(false) }
    val captionListState = rememberLazyListState()
    val effectiveMountedKbIds = remember(knowledgeBases, mountedKbIds) {
        val validIds = knowledgeBases.mapTo(HashSet()) { it.kbId }
        mountedKbIds.filterTo(LinkedHashSet()) { it in validIds }
    }

    LaunchedEffect(uiState.captions.size, uiState.captions.lastOrNull()?.text?.length, captionsExpanded) {
        if (captionsExpanded && uiState.captions.isNotEmpty()) {
            captionListState.animateScrollToItem(uiState.captions.lastIndex)
        }
    }

    val statusTitle = when (uiState.visualState) {
        CallVisualState.CONNECTING -> "正在连接…"
        CallVisualState.RECONNECTING -> "网络重连中…"
        CallVisualState.MUTED -> "已静音"
        CallVisualState.CHECKING_BARGE_IN -> "识别插话中…"
        CallVisualState.SPEAKING -> "正在回答"
        CallVisualState.THINKING -> "思考中…"
        CallVisualState.LISTENING_ACTIVE -> "正在聆听…"
        CallVisualState.LISTENING_IDLE, CallVisualState.OFF -> "请说话"
    }

    val routeLabel = when (uiState.audioRoute) {
        AudioRoute.SPEAKER -> "扬声器"
        AudioRoute.EARPIECE -> "听筒"
        AudioRoute.BLUETOOTH -> "蓝牙"
    }
    val routeIcon = when (uiState.audioRoute) {
        AudioRoute.SPEAKER -> Icons.AutoMirrored.Rounded.VolumeUp
        AudioRoute.EARPIECE -> Icons.Rounded.Hearing
        AudioRoute.BLUETOOTH -> Icons.Rounded.BluetoothAudio
    }

    val targetOrbColor = when (uiState.visualState) {
        CallVisualState.MUTED -> MaterialTheme.colorScheme.outline
        CallVisualState.RECONNECTING -> MaterialTheme.colorScheme.tertiary.copy(alpha = 0.78f)
        CallVisualState.CHECKING_BARGE_IN -> MaterialTheme.colorScheme.tertiary
        CallVisualState.LISTENING_ACTIVE -> MaterialTheme.colorScheme.secondary
        CallVisualState.SPEAKING -> MaterialTheme.colorScheme.primary
        CallVisualState.THINKING -> MaterialTheme.colorScheme.tertiary
        else -> MaterialTheme.colorScheme.primary
    }
    val orbPrimary by animateColorAsState(
        targetValue = targetOrbColor,
        animationSpec = tween(durationMillis = 420),
        label = "orb_color",
    )

    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(MaterialTheme.colorScheme.background),
    ) {
        // 状态自适应柔和氛围光晕背景
        Box(
            modifier = Modifier
                .fillMaxSize()
                .background(
                    Brush.radialGradient(
                        colors = listOf(
                            orbPrimary.copy(alpha = 0.16f),
                            orbPrimary.copy(alpha = 0.04f),
                            Color.Transparent,
                        ),
                        radius = 900f,
                    ),
                ),
        )

        Column(
            modifier = Modifier
                .fillMaxSize()
                .statusBarsPadding()
                .navigationBarsPadding()
                .padding(horizontal = 20.dp, vertical = 14.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                CallSelectorPill(
                    text = voiceLabel,
                    dotColor = orbPrimary,
                    onClick = { showVoiceSheet = true },
                    modifier = Modifier.weight(1f, fill = false),
                )
                Spacer(modifier = Modifier.width(10.dp))
                Surface(
                    shape = FlPillShape,
                    color = MaterialTheme.colorScheme.surfaceContainerHigh,
                    border = BorderStroke(0.6.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.3f)),
                    modifier = Modifier
                        .clip(FlPillShape)
                        .clickable(onClick = handleAudioRouteClick),
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(5.dp),
                    ) {
                        Icon(
                            routeIcon,
                            contentDescription = routeLabel,
                            tint = MaterialTheme.colorScheme.primary,
                            modifier = Modifier.size(16.dp),
                        )
                        Text(routeLabel, style = MaterialTheme.typography.labelMedium, maxLines = 1)
                    }
                }
            }

            Spacer(modifier = Modifier.height(10.dp))
            CallSelectorPill(
                text = if (effectiveMountedKbIds.isEmpty()) "选择知识库（未挂载）" else "已挂载 ${effectiveMountedKbIds.size} 个知识库",
                dotColor = if (effectiveMountedKbIds.isEmpty()) MaterialTheme.colorScheme.outline else MaterialTheme.colorScheme.tertiary,
                onClick = { showKbSheet = true },
            )

            Spacer(modifier = Modifier.weight(1f))

            // 独立子 Composable：仅局部收集高频振幅并驱动 graphicsLayer 动画，杜绝整屏 60fps 重组
            VoiceCallOrb(
                orbPrimary = orbPrimary,
                muted = uiState.muted,
                amplitudeFlow = amplitudeFlow,
            )

            Spacer(modifier = Modifier.height(24.dp))

            Text(
                text = statusTitle,
                style = MaterialTheme.typography.headlineSmall,
                fontWeight = FontWeight.SemiBold,
                color = MaterialTheme.colorScheme.onSurface,
            )
            Spacer(modifier = Modifier.height(6.dp))
            // 独立计时器子 Composable：隔离每秒刷新范围，不触发外层通话页面重组
            CallStatusSubtitle(
                active = uiState.active,
                visualState = uiState.visualState,
                transportLabel = uiState.transportLabel,
                connectionQuality = uiState.connectionQuality,
            )

            if (!uiState.bargeInHint.isNullOrBlank()) {
                Spacer(modifier = Modifier.height(10.dp))
                FlStatusPill(text = uiState.bargeInHint, dotColor = MaterialTheme.colorScheme.primary)
            }

            if (!uiState.error.isNullOrBlank()) {
                Spacer(modifier = Modifier.height(10.dp))
                Surface(
                    shape = RoundedCornerShape(16.dp),
                    color = MaterialTheme.colorScheme.errorContainer,
                ) {
                    Text(
                        text = uiState.error,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onErrorContainer,
                        modifier = Modifier.padding(horizontal = 14.dp, vertical = 8.dp),
                    )
                }
            }

            Spacer(modifier = Modifier.weight(1f))

            // 实时字幕卡片
            if (uiState.captions.isNotEmpty()) {
                Surface(
                    shape = RoundedCornerShape(22.dp),
                    color = MaterialTheme.colorScheme.surfaceContainerLow,
                    border = BorderStroke(0.8.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.28f)),
                    modifier = Modifier
                        .fillMaxWidth()
                        .animateContentSize()
                        .clip(RoundedCornerShape(22.dp))
                        .clickable { captionsExpanded = !captionsExpanded },
                ) {
                    Column(modifier = Modifier.padding(horizontal = 16.dp, vertical = 12.dp)) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                text = if (captionsExpanded) "实时字幕（点击收起）" else "实时字幕（点击展开）",
                                style = MaterialTheme.typography.labelMedium,
                                fontWeight = FontWeight.SemiBold,
                                color = MaterialTheme.colorScheme.primary,
                            )
                            Icon(
                                imageVector = if (captionsExpanded) Icons.Rounded.KeyboardArrowDown else Icons.Rounded.KeyboardArrowUp,
                                contentDescription = null,
                                tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                modifier = Modifier.size(18.dp),
                            )
                        }
                        Spacer(modifier = Modifier.height(8.dp))
                        if (captionsExpanded) {
                            LazyColumn(
                                state = captionListState,
                                modifier = Modifier.heightIn(max = 200.dp),
                                verticalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                items(
                                    items = uiState.captions,
                                    key = { it.id },
                                ) { item ->
                                    val isUser = item.role == CaptionRole.USER
                                    Row(
                                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                                        verticalAlignment = Alignment.Top,
                                    ) {
                                        FlStatusBadge(
                                            text = if (isUser) "你" else "助手",
                                            containerColor = if (isUser) {
                                                MaterialTheme.colorScheme.surfaceContainerHigh
                                            } else {
                                                MaterialTheme.colorScheme.primaryContainer
                                            },
                                            contentColor = if (isUser) {
                                                MaterialTheme.colorScheme.onSurfaceVariant
                                            } else {
                                                MaterialTheme.colorScheme.onPrimaryContainer
                                            },
                                        )
                                        Text(
                                            text = item.text,
                                            style = MaterialTheme.typography.bodyMedium,
                                            color = if (isUser) MaterialTheme.colorScheme.onSurfaceVariant else MaterialTheme.colorScheme.onSurface,
                                            modifier = Modifier.weight(1f),
                                        )
                                    }
                                }
                            }
                        } else {
                            val latest = uiState.captions.last()
                            val isUser = latest.role == CaptionRole.USER
                            Row(
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                FlStatusBadge(
                                    text = if (isUser) "你" else "助手",
                                    containerColor = if (isUser) {
                                        MaterialTheme.colorScheme.surfaceContainerHigh
                                    } else {
                                        MaterialTheme.colorScheme.primaryContainer
                                    },
                                    contentColor = if (isUser) {
                                        MaterialTheme.colorScheme.onSurfaceVariant
                                    } else {
                                        MaterialTheme.colorScheme.onPrimaryContainer
                                    },
                                )
                                Text(
                                    text = latest.text,
                                    style = MaterialTheme.typography.bodyMedium,
                                    maxLines = 2,
                                    overflow = TextOverflow.Ellipsis,
                                    color = MaterialTheme.colorScheme.onSurface,
                                    modifier = Modifier.weight(1f),
                                )
                            }
                        }
                    }
                }
                Spacer(modifier = Modifier.height(16.dp))
            }

            // 底部悬浮控制舱
            val canInterrupt = uiState.visualState == CallVisualState.SPEAKING || uiState.visualState == CallVisualState.THINKING
            Surface(
                shape = RoundedCornerShape(30.dp),
                color = MaterialTheme.colorScheme.surfaceContainerLow,
                border = BorderStroke(0.8.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.28f)),
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(bottom = 6.dp),
            ) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 16.dp, vertical = 14.dp),
                    horizontalArrangement = Arrangement.SpaceEvenly,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(horizontalAlignment = Alignment.CenterHorizontally) {
                        FilledTonalIconButton(
                            onClick = onToggleMute,
                            modifier = Modifier.size(56.dp),
                            colors = IconButtonDefaults.filledTonalIconButtonColors(
                                containerColor = if (uiState.muted) {
                                    MaterialTheme.colorScheme.tertiaryContainer
                                } else {
                                    MaterialTheme.colorScheme.surfaceContainerHigh
                                },
                            ),
                        ) {
                            Icon(
                                imageVector = if (uiState.muted) Icons.Rounded.MicOff else Icons.Rounded.Mic,
                                contentDescription = if (uiState.muted) "取消静音" else "静音",
                                modifier = Modifier.size(24.dp),
                            )
                        }
                        Spacer(modifier = Modifier.height(6.dp))
                        Text(
                            if (uiState.muted) "已静音" else "静音",
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }

                    Column(horizontalAlignment = Alignment.CenterHorizontally) {
                        FilledIconButton(
                            onClick = onHangUp,
                            modifier = Modifier.size(68.dp),
                            colors = IconButtonDefaults.filledIconButtonColors(
                                containerColor = MaterialTheme.colorScheme.error,
                                contentColor = MaterialTheme.colorScheme.onError,
                            ),
                        ) {
                            Icon(
                                imageVector = Icons.Rounded.CallEnd,
                                contentDescription = "挂断通话",
                                modifier = Modifier.size(28.dp),
                            )
                        }
                        Spacer(modifier = Modifier.height(6.dp))
                        Text(
                            "挂断",
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.error,
                            fontWeight = FontWeight.Medium,
                        )
                    }

                    Column(horizontalAlignment = Alignment.CenterHorizontally) {
                        FilledTonalIconButton(
                            onClick = onManualInterrupt,
                            enabled = canInterrupt,
                            modifier = Modifier.size(56.dp),
                        ) {
                            Icon(
                                imageVector = Icons.Rounded.Stop,
                                contentDescription = "手动打断",
                                modifier = Modifier.size(24.dp),
                            )
                        }
                        Spacer(modifier = Modifier.height(6.dp))
                        Text(
                            "打断",
                            style = MaterialTheme.typography.labelSmall,
                            color = if (canInterrupt) {
                                MaterialTheme.colorScheme.onSurfaceVariant
                            } else {
                                MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.45f)
                            },
                        )
                    }
                }
            }
        }
    }

    if (showVoiceSheet) {
        val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
        ModalBottomSheet(
            onDismissRequest = { showVoiceSheet = false },
            sheetState = sheetState,
        ) {
            VoicePickerSheetContent(
                voiceConfig = voiceConfig,
                selectedVoiceId = selectedVoiceId,
                selectedVoiceIsSystem = selectedVoiceIsSystem,
                downloadedVoiceIds = downloadedVoiceIds,
                onSelect = { id, isSystem ->
                    onSelectVoice(id, isSystem)
                    showVoiceSheet = false
                },
            )
        }
    }

    if (showKbSheet) {
        val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
        ModalBottomSheet(
            onDismissRequest = { showKbSheet = false },
            sheetState = sheetState,
        ) {
            KnowledgePickerSheetContent(
                knowledgeBases = knowledgeBases,
                mountedKbIds = effectiveMountedKbIds,
                onToggle = onToggleKb,
                onClear = onClearKbs,
            )
        }
    }
}

@Composable
private fun VoiceCallOrb(
    orbPrimary: Color,
    muted: Boolean,
    amplitudeFlow: StateFlow<Float>,
) {
    val amplitude by amplitudeFlow.collectAsState()
    val infiniteTransition = rememberInfiniteTransition(label = "orb_breathe")
    val breatheScale = infiniteTransition.animateFloat(
        initialValue = 0.95f,
        targetValue = 1.07f,
        animationSpec = infiniteRepeatable(
            animation = tween(durationMillis = 1900, easing = FastOutSlowInEasing),
            repeatMode = RepeatMode.Reverse,
        ),
        label = "breathe",
    )
    val outerWaveScale = infiniteTransition.animateFloat(
        initialValue = 0.98f,
        targetValue = 1.15f,
        animationSpec = infiniteRepeatable(
            animation = tween(durationMillis = 2400, easing = FastOutSlowInEasing),
            repeatMode = RepeatMode.Reverse,
        ),
        label = "outer_wave",
    )
    val ampBoost = animateFloatAsState(
        targetValue = if (muted) 0f else (amplitude * 0.24f),
        animationSpec = tween(durationMillis = 120),
        label = "amp_boost",
    )

    // 三层声波响应光球（在绘制阶段通过 graphicsLayer 读取动画值，避免触发测量/布局重组）
    Box(
        modifier = Modifier.size(236.dp),
        contentAlignment = Alignment.Center,
    ) {
        Box(
            modifier = Modifier
                .size(220.dp)
                .graphicsLayer {
                    val s = outerWaveScale.value + ampBoost.value * 0.9f
                    scaleX = s
                    scaleY = s
                }
                .clip(CircleShape)
                .background(orbPrimary.copy(alpha = 0.09f)),
        )
        Box(
            modifier = Modifier
                .size(182.dp)
                .graphicsLayer {
                    val s = breatheScale.value + ampBoost.value
                    scaleX = s
                    scaleY = s
                }
                .clip(CircleShape)
                .background(orbPrimary.copy(alpha = 0.18f)),
        )
        Box(
            modifier = Modifier
                .size(138.dp)
                .graphicsLayer {
                    val s = 1f + ampBoost.value * 0.72f
                    scaleX = s
                    scaleY = s
                }
                .clip(CircleShape)
                .background(
                    Brush.radialGradient(
                        colors = listOf(
                            orbPrimary,
                            orbPrimary.copy(alpha = 0.68f),
                        ),
                    ),
                ),
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                imageVector = if (muted) Icons.Rounded.MicOff else Icons.Rounded.GraphicEq,
                contentDescription = null,
                tint = MaterialTheme.colorScheme.onPrimary,
                modifier = Modifier.size(44.dp),
            )
        }
    }
}

@Composable
private fun CallStatusSubtitle(
    active: Boolean,
    visualState: CallVisualState,
    transportLabel: String,
    connectionQuality: String,
) {
    var elapsedSeconds by remember(active) { mutableIntStateOf(0) }

    LaunchedEffect(active) {
        if (!active) return@LaunchedEffect
        elapsedSeconds = 0
        while (true) {
            delay(1000)
            elapsedSeconds += 1
        }
    }

    val statusSub = when (visualState) {
        CallVisualState.CONNECTING -> "启用全双工音频与回声消除"
        CallVisualState.RECONNECTING -> "正在尝试恢复语音通道，请稍候"
        CallVisualState.MUTED -> "轻点下方麦克风恢复对话"
        CallVisualState.CHECKING_BARGE_IN -> "随口附和不会中断播报"
        CallVisualState.SPEAKING -> "直接开口即可打断"
        CallVisualState.THINKING -> "正在生成语音回复"
        CallVisualState.LISTENING_ACTIVE -> "说完停顿自动发送"
        CallVisualState.LISTENING_IDLE, CallVisualState.OFF -> {
            val durationText = "%02d:%02d".format(elapsedSeconds / 60, elapsedSeconds % 60)
            val transportSuffix = transportLabel.takeIf { it.isNotBlank() }?.let { "$it · " }.orEmpty()
            "${transportSuffix}通话中 · $durationText"
        }
    }

    val qualityBadge = when (connectionQuality) {
        "lost" -> "网络中断"
        "poor" -> "弱网"
        else -> null
    }

    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(
            text = statusSub,
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            textAlign = TextAlign.Center,
        )
        if (qualityBadge != null) {
            FlStatusBadge(
                text = qualityBadge,
                containerColor = if (connectionQuality == "lost") {
                    MaterialTheme.colorScheme.errorContainer
                } else {
                    MaterialTheme.colorScheme.tertiaryContainer
                },
                contentColor = if (connectionQuality == "lost") {
                    MaterialTheme.colorScheme.onErrorContainer
                } else {
                    MaterialTheme.colorScheme.onTertiaryContainer
                },
            )
        }
    }
}

@Composable
private fun CallSelectorPill(
    text: String,
    dotColor: Color,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Surface(
        modifier = modifier
            .clip(FlPillShape)
            .clickable(onClick = onClick),
        shape = FlPillShape,
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
        border = BorderStroke(0.6.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.3f)),
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 12.dp, vertical = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Box(
                modifier = Modifier
                    .size(7.dp)
                    .clip(CircleShape)
                    .background(dotColor),
            )
            Text(
                text = text,
                style = MaterialTheme.typography.labelMedium,
                color = MaterialTheme.colorScheme.onSurface,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f, fill = false),
            )
            Icon(
                imageVector = Icons.Rounded.KeyboardArrowDown,
                contentDescription = null,
                tint = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.size(16.dp),
            )
        }
    }
}

@Composable
private fun VoicePickerSheetContent(
    voiceConfig: VoiceConfiguration?,
    selectedVoiceId: String,
    selectedVoiceIsSystem: Boolean,
    downloadedVoiceIds: Set<String>,
    onSelect: (voiceId: String, isSystem: Boolean) -> Unit,
) {
    val customVoices = voiceConfig?.voices.orEmpty()
    val systemVoices = voiceConfig?.systemVoices.orEmpty()

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .navigationBarsPadding()
            .padding(horizontal = 20.dp, vertical = 8.dp),
    ) {
        Text(
            text = "切换音色模型",
            style = MaterialTheme.typography.titleMedium,
            fontWeight = FontWeight.SemiBold,
        )
        Spacer(modifier = Modifier.height(4.dp))
        Text(
            text = "切换后将在下一句回复即时生效，无需挂断通话",
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Spacer(modifier = Modifier.height(12.dp))

        if (customVoices.isEmpty() && systemVoices.isEmpty()) {
            Text(
                text = "暂无可用音色，请稍后重试",
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(vertical = 20.dp),
            )
        } else {
            LazyColumn(
                modifier = Modifier.heightIn(max = 380.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                if (customVoices.isNotEmpty()) {
                    item {
                        Text(
                            text = "我的音色",
                            style = MaterialTheme.typography.labelMedium,
                            color = MaterialTheme.colorScheme.primary,
                            modifier = Modifier.padding(top = 4.dp, bottom = 2.dp),
                        )
                    }
                    items(customVoices, key = { "custom_${it.id}" }) { voice ->
                        val selected = !selectedVoiceIsSystem && selectedVoiceId == voice.id
                        val isLocalReady = voice.id in downloadedVoiceIds
                        VoiceOptionRow(
                            title = voice.name,
                            badge = if (isLocalReady) "端侧已就绪" else if (voice.isLocal) "自定义 ONNX" else "云端音色",
                            badgeAccent = isLocalReady,
                            selected = selected,
                            onClick = { onSelect(voice.id, false) },
                        )
                    }
                }
                if (systemVoices.isNotEmpty()) {
                    item {
                        Text(
                            text = "系统预置音色",
                            style = MaterialTheme.typography.labelMedium,
                            color = MaterialTheme.colorScheme.primary,
                            modifier = Modifier.padding(top = 8.dp, bottom = 2.dp),
                        )
                    }
                    items(systemVoices, key = { "sys_${it.id}" }) { voice ->
                        val selected = selectedVoiceIsSystem && selectedVoiceId == voice.id
                        VoiceOptionRow(
                            title = voice.label,
                            badge = if (voice.isFree) "免费云端" else "系统云端",
                            badgeAccent = false,
                            selected = selected,
                            onClick = { onSelect(voice.id, true) },
                        )
                    }
                }
            }
        }
        Spacer(modifier = Modifier.height(12.dp))
    }
}

@Composable
private fun VoiceOptionRow(
    title: String,
    badge: String,
    badgeAccent: Boolean,
    selected: Boolean,
    onClick: () -> Unit,
) {
    Surface(
        shape = RoundedCornerShape(16.dp),
        color = if (selected) {
            MaterialTheme.colorScheme.primaryContainer.copy(alpha = 0.55f)
        } else {
            MaterialTheme.colorScheme.surfaceContainerLow
        },
        border = BorderStroke(
            width = if (selected) 1.dp else 0.6.dp,
            color = if (selected) {
                MaterialTheme.colorScheme.primary
            } else {
                MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.3f)
            },
        ),
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(16.dp))
            .clickable(onClick = onClick),
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 14.dp, vertical = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = title,
                    style = MaterialTheme.typography.bodyMedium,
                    fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Spacer(modifier = Modifier.height(4.dp))
                FlStatusBadge(
                    text = badge,
                    containerColor = if (badgeAccent) {
                        MaterialTheme.colorScheme.tertiaryContainer
                    } else {
                        MaterialTheme.colorScheme.surfaceContainerHigh
                    },
                    contentColor = if (badgeAccent) {
                        MaterialTheme.colorScheme.onTertiaryContainer
                    } else {
                        MaterialTheme.colorScheme.onSurfaceVariant
                    },
                )
            }
            if (selected) {
                Icon(
                    imageVector = Icons.Rounded.Check,
                    contentDescription = "已选中",
                    tint = MaterialTheme.colorScheme.primary,
                    modifier = Modifier.size(20.dp),
                )
            }
        }
    }
}

@Composable
private fun KnowledgePickerSheetContent(
    knowledgeBases: List<KnowledgeBaseItem>,
    mountedKbIds: Set<String>,
    onToggle: (kbId: String) -> Unit,
    onClear: () -> Unit,
) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .navigationBarsPadding()
            .padding(horizontal = 20.dp, vertical = 8.dp),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column {
                Text(
                    text = "挂载知识库",
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.SemiBold,
                )
                Text(
                    text = "勾选后下一轮语音问答即可检索对应知识库",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            if (mountedKbIds.isNotEmpty()) {
                TextButton(onClick = onClear) {
                    Text("清空")
                }
            }
        }
        Spacer(modifier = Modifier.height(12.dp))

        if (knowledgeBases.isEmpty()) {
            Text(
                text = "暂无知识库，可先在知识库页面创建并导入文档",
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(vertical = 20.dp),
            )
        } else {
            LazyColumn(
                modifier = Modifier.heightIn(max = 380.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                items(knowledgeBases, key = { it.kbId }) { kb ->
                    val checked = kb.kbId in mountedKbIds
                    Surface(
                        shape = RoundedCornerShape(16.dp),
                        color = if (checked) {
                            MaterialTheme.colorScheme.tertiaryContainer.copy(alpha = 0.45f)
                        } else {
                            MaterialTheme.colorScheme.surfaceContainerLow
                        },
                        border = BorderStroke(
                            width = if (checked) 1.dp else 0.6.dp,
                            color = if (checked) {
                                MaterialTheme.colorScheme.tertiary
                            } else {
                                MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.3f)
                            },
                        ),
                        modifier = Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(16.dp))
                            .clickable { onToggle(kb.kbId) },
                    ) {
                        Row(
                            modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            Checkbox(
                                checked = checked,
                                onCheckedChange = { onToggle(kb.kbId) },
                            )
                            Column(modifier = Modifier.weight(1f)) {
                                Text(
                                    text = kb.name,
                                    style = MaterialTheme.typography.bodyMedium,
                                    fontWeight = if (checked) FontWeight.SemiBold else FontWeight.Normal,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                                Text(
                                    text = "${kb.readyDocCount} 篇就绪文档" + if (kb.description.isNotBlank()) " · ${kb.description}" else "",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                        }
                    }
                }
            }
        }
        Spacer(modifier = Modifier.height(12.dp))
    }
}
