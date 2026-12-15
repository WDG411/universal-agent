package com.agentreact.android.ui.voice

import android.Manifest
import android.content.pm.PackageManager
import android.os.Build
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.animateColorAsState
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
import androidx.compose.material.icons.automirrored.rounded.VolumeUp
import androidx.compose.material.icons.rounded.BluetoothAudio
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.ExpandMore
import androidx.compose.material.icons.rounded.Hearing
import androidx.compose.material.icons.rounded.Mic
import androidx.compose.material.icons.rounded.MicOff
import androidx.compose.material.icons.rounded.Stop
import androidx.compose.material.icons.rounded.VideocamOff
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledTonalIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButtonDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import com.agentreact.android.core.audio.AudioRoute
import com.agentreact.android.core.network.VoiceConfiguration
import com.agentreact.android.ui.theme.FlInnerShape
import com.agentreact.android.ui.theme.FlStatusPill
import com.agentreact.android.ui.theme.LocalOnToggleTheme
import com.agentreact.android.ui.theme.LocalSemanticColors
import com.agentreact.android.ui.theme.ThemeToggleButton
import com.agentreact.android.voice.CallVisualState
import com.agentreact.android.voice.CaptionRole
import com.agentreact.android.voice.VoiceCallUiState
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
    onSelectVoice: (voiceId: String, isSystem: Boolean) -> Unit,
    onRefreshVoiceConfig: () -> Unit = {},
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
    var showAudioRouteMenu by remember { mutableStateOf(false) }
    val captionListState = rememberLazyListState()
    val onToggleTheme = LocalOnToggleTheme.current
    val semantics = LocalSemanticColors.current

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
        // 顶部栏：左音色选择胶囊 + 右音频路由胶囊下拉 & 主题切换钮（最右）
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
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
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

                    ThemeToggleButton(
                        onToggle = onToggleTheme,
                        size = 36.dp,
                        containerColor = MaterialTheme.colorScheme.surfaceContainerLow,
                        borderColor = MaterialTheme.colorScheme.outlineVariant,
                    )
                }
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
        LaunchedEffect(Unit) {
            onRefreshVoiceConfig()
        }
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
}
