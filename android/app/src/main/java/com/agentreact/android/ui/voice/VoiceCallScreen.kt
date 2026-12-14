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
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.ExpandMore
import androidx.compose.material.icons.rounded.GraphicEq
import androidx.compose.material.icons.rounded.Hearing
import androidx.compose.material.icons.rounded.KeyboardArrowDown
import androidx.compose.material.icons.rounded.KeyboardArrowUp
import androidx.compose.material.icons.rounded.Mic
import androidx.compose.material.icons.rounded.MicOff
import androidx.compose.material.icons.rounded.Stop
import androidx.compose.material.icons.rounded.VideocamOff
import androidx.compose.material3.Checkbox
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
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
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import com.agentreact.android.core.audio.AudioRoute
import com.agentreact.android.core.network.KnowledgeBaseItem
import com.agentreact.android.core.network.VoiceConfiguration
import com.agentreact.android.ui.theme.AppMonoTypography
import com.agentreact.android.ui.theme.FlInnerShape
import com.agentreact.android.ui.theme.FlPillShape
import com.agentreact.android.ui.theme.FlStatusBadge
import com.agentreact.android.ui.theme.FlStatusPill
import com.agentreact.android.ui.theme.LocalOnToggleTheme
import com.agentreact.android.ui.theme.LocalSemanticColors
import com.agentreact.android.ui.theme.ThemeToggleButton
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
    var showVoiceSheet by remember { mutableStateOf(false) }
    var showKbSheet by remember { mutableStateOf(false) }
    var showAudioRouteMenu by remember { mutableStateOf(false) }
    val captionListState = rememberLazyListState()
    val onToggleTheme = LocalOnToggleTheme.current
    val semantics = LocalSemanticColors.current
    val effectiveMountedKbIds = remember(knowledgeBases, mountedKbIds) {
        val validIds = knowledgeBases.mapTo(HashSet()) { it.kbId }
        mountedKbIds.filterTo(LinkedHashSet()) { it in validIds }
    }

    LaunchedEffect(uiState.captions.size, uiState.captions.lastOrNull()?.text?.length) {
        if (uiState.captions.isNotEmpty()) {
            captionListState.animateScrollToItem(uiState.captions.lastIndex)
        }
    }

    val statusTitle = when (uiState.visualState) {
        CallVisualState.CONNECTING -> "正在连接…"
        CallVisualState.RECONNECTING -> "网络重连中…"
        CallVisualState.MUTED -> "麦克风已静音"
        CallVisualState.SOFT_PAUSED -> "已暂停播报"
        CallVisualState.SPEAKING -> "正在播报…"
        CallVisualState.THINKING -> "正在思考…"
        CallVisualState.LISTENING_ACTIVE -> "正在聆听…"
        CallVisualState.LISTENING_IDLE, CallVisualState.OFF -> "正在聆听…"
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
        CallVisualState.SPEAKING -> MaterialTheme.colorScheme.primary
        else -> MaterialTheme.colorScheme.secondaryContainer
    }
    val orbPrimary by animateColorAsState(
        targetValue = targetOrbColor,
        animationSpec = tween(durationMillis = 420),
        label = "orb_color",
    )

    Column(
        modifier = Modifier
            .fillMaxSize()
            .background(MaterialTheme.colorScheme.background)
            .statusBarsPadding()
            .navigationBarsPadding()
            .padding(horizontal = 16.dp, vertical = 16.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.SpaceBetween,
    ) {
        // 顶部栏：左音色选择胶囊 + 右主题切换钮 & 音频路由胶囊下拉
        Column(
            modifier = Modifier.fillMaxWidth(),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Surface(
                    shape = CircleShape,
                    color = MaterialTheme.colorScheme.surfaceContainerLow,
                    border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant),
                    modifier = Modifier
                        .weight(1f, fill = false)
                        .clip(CircleShape)
                        .clickable { showVoiceSheet = true },
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 7.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        Box(
                            modifier = Modifier
                                .size(8.dp)
                                .clip(CircleShape)
                                .background(MaterialTheme.colorScheme.primary),
                        )
                        Text(
                            text = voiceLabel,
                            style = MaterialTheme.typography.labelMedium,
                            color = MaterialTheme.colorScheme.onSurface,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f, fill = false),
                        )
                        Icon(
                            imageVector = Icons.Rounded.ExpandMore,
                            contentDescription = null,
                            tint = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.size(16.dp),
                        )
                    }
                }

                Spacer(modifier = Modifier.width(8.dp))

                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    ThemeToggleButton(
                        onToggle = onToggleTheme,
                        size = 36.dp,
                        containerColor = MaterialTheme.colorScheme.surfaceContainerLow,
                        borderColor = MaterialTheme.colorScheme.outlineVariant,
                    )

                    Box {
                        Surface(
                            shape = CircleShape,
                            color = MaterialTheme.colorScheme.surfaceContainerHigh,
                            border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant),
                            modifier = Modifier
                                .clip(CircleShape)
                                .clickable { showAudioRouteMenu = true },
                        ) {
                            Row(
                                modifier = Modifier.padding(horizontal = 12.dp, vertical = 7.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(5.dp),
                            ) {
                                Icon(
                                    imageVector = routeIcon,
                                    contentDescription = routeLabel,
                                    tint = MaterialTheme.colorScheme.primary,
                                    modifier = Modifier.size(16.dp),
                                )
                                Text(
                                    text = routeLabel,
                                    style = MaterialTheme.typography.labelMedium,
                                    color = MaterialTheme.colorScheme.onSurface,
                                    maxLines = 1,
                                )
                                Icon(
                                    imageVector = Icons.Rounded.ExpandMore,
                                    contentDescription = null,
                                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                    modifier = Modifier.size(15.dp),
                                )
                            }
                        }

                        DropdownMenu(
                            expanded = showAudioRouteMenu,
                            onDismissRequest = { showAudioRouteMenu = false },
                            shape = FlInnerShape,
                            containerColor = semantics.cardSurface,
                            modifier = Modifier.width(144.dp),
                        ) {
                            listOf(
                                Triple(AudioRoute.SPEAKER, "扬声器", Icons.AutoMirrored.Rounded.VolumeUp),
                                Triple(AudioRoute.EARPIECE, "听筒", Icons.Rounded.Hearing),
                                Triple(AudioRoute.BLUETOOTH, "蓝牙", Icons.Rounded.BluetoothAudio),
                            ).forEach { (route, label, icon) ->
                                val isSelected = uiState.audioRoute == route
                                DropdownMenuItem(
                                    text = {
                                        Text(
                                            text = label,
                                            style = MaterialTheme.typography.bodyMedium,
                                            color = if (isSelected) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurface,
                                        )
                                    },
                                    leadingIcon = {
                                        Icon(
                                            imageVector = icon,
                                            contentDescription = null,
                                            tint = if (isSelected) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
                                            modifier = Modifier.size(18.dp),
                                        )
                                    },
                                    trailingIcon = if (isSelected) {
                                        {
                                            Icon(
                                                imageVector = Icons.Rounded.Check,
                                                contentDescription = null,
                                                tint = MaterialTheme.colorScheme.primary,
                                                modifier = Modifier.size(18.dp),
                                            )
                                        }
                                    } else {
                                        null
                                    },
                                    onClick = {
                                        showAudioRouteMenu = false
                                        if (!isSelected) {
                                            handleAudioRouteClick()
                                        }
                                    },
                                )
                            }
                        }
                    }
                }
            }

            if (knowledgeBases.isNotEmpty()) {
                CallSelectorPill(
                    text = if (effectiveMountedKbIds.isEmpty()) "选择知识库（未挂载）" else "已挂载 ${effectiveMountedKbIds.size} 个知识库",
                    dotColor = if (effectiveMountedKbIds.isEmpty()) MaterialTheme.colorScheme.outline else MaterialTheme.colorScheme.primary,
                    onClick = { showKbSheet = true },
                )
            }
        }

        // 中央区：256dp 居中柔光球 + 无边框实时转写流
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .weight(1f)
                .padding(vertical = 12.dp),
            contentAlignment = Alignment.Center,
        ) {
            VoiceCallOrb(
                orbPrimary = orbPrimary,
                visualState = uiState.visualState,
                muted = uiState.muted,
                isDark = semantics.isDark,
                amplitudeFlow = amplitudeFlow,
            )

            if (uiState.captions.isNotEmpty()) {
                LazyColumn(
                    state = captionListState,
                    modifier = Modifier
                        .fillMaxSize()
                        .padding(horizontal = 8.dp),
                    verticalArrangement = Arrangement.spacedBy(16.dp, Alignment.CenterVertically),
                ) {
                    items(
                        items = uiState.captions,
                        key = { it.id },
                    ) { item ->
                        val isUser = item.role == CaptionRole.USER
                        Text(
                            text = item.text,
                            style = MaterialTheme.typography.bodyLarge,
                            color = if (isUser) {
                                MaterialTheme.colorScheme.onSurfaceVariant
                            } else {
                                MaterialTheme.colorScheme.onSurface
                            },
                            textAlign = TextAlign.Center,
                            modifier = Modifier.fillMaxWidth(),
                        )
                    }
                }
            }
        }

        // 底部状态指示器 + 3×64dp 纯图标圆形控制栏
        Column(
            modifier = Modifier.fillMaxWidth(),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            if (!uiState.bargeInHint.isNullOrBlank()) {
                FlStatusPill(text = uiState.bargeInHint, dotColor = MaterialTheme.colorScheme.primary)
            }

            if (!uiState.error.isNullOrBlank()) {
                Surface(
                    shape = FlInnerShape,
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

            Column(
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                VoiceStateDots(visualState = uiState.visualState)
                Text(
                    text = statusTitle,
                    style = MaterialTheme.typography.bodyMedium,
                    fontWeight = FontWeight.Medium,
                    color = MaterialTheme.colorScheme.onSurface,
                )
                CallStatusSubtitle(
                    active = uiState.active,
                    visualState = uiState.visualState,
                    connectionQuality = uiState.connectionQuality,
                )
            }

            val canInterrupt = uiState.visualState == CallVisualState.SPEAKING ||
                uiState.visualState == CallVisualState.THINKING ||
                uiState.visualState == CallVisualState.SOFT_PAUSED

            Row(
                horizontalArrangement = Arrangement.spacedBy(16.dp),
                verticalAlignment = Alignment.CenterVertically,
                modifier = Modifier.padding(bottom = 8.dp),
            ) {
                // 左：64dp 静音按钮
                FilledTonalIconButton(
                    onClick = onToggleMute,
                    modifier = Modifier.size(64.dp),
                    shape = CircleShape,
                    colors = IconButtonDefaults.filledTonalIconButtonColors(
                        containerColor = if (uiState.muted) {
                            MaterialTheme.colorScheme.errorContainer
                        } else {
                            MaterialTheme.colorScheme.surfaceContainerLowest
                        },
                        contentColor = if (uiState.muted) {
                            MaterialTheme.colorScheme.onErrorContainer
                        } else {
                            MaterialTheme.colorScheme.onSurface
                        },
                    ),
                ) {
                    Icon(
                        imageVector = if (uiState.muted) Icons.Rounded.MicOff else Icons.Rounded.Mic,
                        contentDescription = if (uiState.muted) "取消静音" else "静音",
                        modifier = Modifier.size(28.dp),
                    )
                }

                // 中：64dp 挂断按钮（surfaceContainerHigh + error 色 Close）
                FilledTonalIconButton(
                    onClick = onHangUp,
                    modifier = Modifier.size(64.dp),
                    shape = CircleShape,
                    colors = IconButtonDefaults.filledTonalIconButtonColors(
                        containerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
                        contentColor = MaterialTheme.colorScheme.error,
                    ),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.Close,
                        contentDescription = "挂断通话",
                        modifier = Modifier.size(28.dp),
                    )
                }

                // 右：64dp 辅助控制按钮（播报/思考时一键打断，空闲时显示视频占位图标）
                FilledTonalIconButton(
                    onClick = { if (canInterrupt) onManualInterrupt() },
                    enabled = canInterrupt,
                    modifier = Modifier.size(64.dp),
                    shape = CircleShape,
                    colors = IconButtonDefaults.filledTonalIconButtonColors(
                        containerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
                        contentColor = MaterialTheme.colorScheme.onSurface,
                        disabledContainerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
                        disabledContentColor = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.55f),
                    ),
                ) {
                    Icon(
                        imageVector = if (canInterrupt) Icons.Rounded.Stop else Icons.Rounded.VideocamOff,
                        contentDescription = if (canInterrupt) "手动打断" else "视频暂未开启",
                        modifier = Modifier.size(28.dp),
                    )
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
private fun VoiceStateDots(visualState: CallVisualState) {
    val infiniteTransition = rememberInfiniteTransition(label = "voice_dots")
    val isWave = visualState == CallVisualState.CONNECTING ||
        visualState == CallVisualState.RECONNECTING ||
        visualState == CallVisualState.THINKING
    val periodMs = if (visualState == CallVisualState.THINKING) 540 else 900
    val dotColor = if (visualState == CallVisualState.SPEAKING) {
        MaterialTheme.colorScheme.primary
    } else {
        MaterialTheme.colorScheme.outline
    }

    Row(
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        repeat(3) { idx ->
            val scale by infiniteTransition.animateFloat(
                initialValue = if (visualState == CallVisualState.MUTED) 1f else 0.78f,
                targetValue = if (visualState == CallVisualState.MUTED) 1f else if (isWave) 1.32f else 1.08f,
                animationSpec = infiniteRepeatable(
                    animation = tween(
                        durationMillis = periodMs,
                        delayMillis = idx * 150,
                        easing = FastOutSlowInEasing,
                    ),
                    repeatMode = RepeatMode.Reverse,
                ),
                label = "dot_$idx",
            )
            Box(
                modifier = Modifier
                    .size(10.dp)
                    .graphicsLayer {
                        scaleX = scale
                        scaleY = scale
                        alpha = if (visualState == CallVisualState.MUTED) 0.35f else 0.9f
                    }
                    .clip(CircleShape)
                    .background(dotColor),
            )
        }
    }
}

@Composable
private fun VoiceCallOrb(
    orbPrimary: Color,
    visualState: CallVisualState,
    muted: Boolean,
    isDark: Boolean,
    amplitudeFlow: StateFlow<Float>,
) {
    val amplitude by amplitudeFlow.collectAsState()
    val infiniteTransition = rememberInfiniteTransition(label = "orb_breathe")
    val breatheDuration = when (visualState) {
        CallVisualState.THINKING -> 1800
        else -> 2400
    }
    val breatheTarget = when (visualState) {
        CallVisualState.MUTED -> 1.0f
        CallVisualState.THINKING -> 1.05f
        CallVisualState.CONNECTING, CallVisualState.RECONNECTING -> 1.08f
        else -> 1.12f
    }
    val breatheScale = infiniteTransition.animateFloat(
        initialValue = 1.0f,
        targetValue = breatheTarget,
        animationSpec = infiniteRepeatable(
            animation = tween(durationMillis = breatheDuration, easing = FastOutSlowInEasing),
            repeatMode = RepeatMode.Reverse,
        ),
        label = "breathe",
    )
    val ampBoost = animateFloatAsState(
        targetValue = if (muted) 0f else (amplitude * 0.22f),
        animationSpec = tween(durationMillis = 120),
        label = "amp_boost",
    )

    val baseAlpha = when {
        muted -> 0.15f
        visualState == CallVisualState.SPEAKING -> 0.20f
        isDark -> 0.25f
        else -> 0.45f
    }

    // 256dp 居中柔和光球（在绘制阶段通过 graphicsLayer 读取动画值，杜绝整屏 60fps 重组）
    Box(
        modifier = Modifier.size(256.dp),
        contentAlignment = Alignment.Center,
    ) {
        Box(
            modifier = Modifier
                .size(256.dp)
                .graphicsLayer {
                    val s = if (muted) 1f else breatheScale.value + ampBoost.value
                    scaleX = s
                    scaleY = s
                }
                .clip(CircleShape)
                .background(orbPrimary.copy(alpha = baseAlpha)),
        )
        Box(
            modifier = Modifier
                .size(184.dp)
                .graphicsLayer {
                    val s = if (muted) 1f else 1f + (breatheScale.value - 1f) * 0.65f + ampBoost.value * 0.8f
                    scaleX = s
                    scaleY = s
                }
                .clip(CircleShape)
                .background(orbPrimary.copy(alpha = (baseAlpha * 1.25f).coerceAtMost(0.55f))),
        )
    }
}

@Composable
private fun CallStatusSubtitle(
    active: Boolean,
    visualState: CallVisualState,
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
        CallVisualState.CONNECTING -> "正在准备语音对话"
        CallVisualState.RECONNECTING -> "正在尝试恢复语音通话，请稍候"
        CallVisualState.MUTED -> "轻点下方麦克风恢复对话"
        CallVisualState.SOFT_PAUSED -> "继续说话可打断，停顿后恢复回答"
        CallVisualState.SPEAKING -> "直接开口即可打断"
        CallVisualState.THINKING -> "正在生成语音回复"
        CallVisualState.LISTENING_ACTIVE -> "说完停顿自动发送"
        CallVisualState.LISTENING_IDLE, CallVisualState.OFF -> {
            val durationText = "%02d:%02d".format(elapsedSeconds / 60, elapsedSeconds % 60)
            "通话中 · $durationText"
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
            text = "切换音色",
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
                        VoiceOptionRow(
                            title = voice.name,
                            badge = "专属音色",
                            badgeAccent = false,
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
                            badge = if (voice.isFree) "免费" else "系统音色",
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
