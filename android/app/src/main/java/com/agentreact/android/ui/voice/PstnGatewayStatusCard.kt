package com.agentreact.android.ui.voice

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Bluetooth
import androidx.compose.material.icons.rounded.BluetoothConnected
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.agentreact.android.ui.theme.FlInnerShape
import com.agentreact.android.ui.theme.FlPillShape
import com.agentreact.android.voice.PstnMonitorUiState

/**
 * 统一的代打电话说话风格预设（供 [PstnPersonaEditorCard] 与设置页分身编辑抽屉共用，消除重复定义）。
 */
internal val PSTN_SPEAKING_STYLE_PRESETS = listOf(
    "随和简洁",
    "礼貌客气",
    "干脆直接",
    "熟人自然",
    "商务正式",
)

@Composable
internal fun PstnGatewayStatusCard(
    uiState: PstnMonitorUiState,
    onRefreshStatus: () -> Unit,
    onEnableBluetoothPairing: () -> Unit,
) {
    val drv = uiState.driverStatus
    val isReady = drv?.ready == true
    val isBluez = (drv?.driver ?: uiState.driverKind) == "bluez_hfp"

    Surface(
        shape = FlInnerShape,
        color = if (isReady) {
            MaterialTheme.colorScheme.primaryContainer.copy(alpha = 0.45f)
        } else {
            MaterialTheme.colorScheme.surfaceContainerHigh
        },
        border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.6f)),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 12.dp, vertical = 10.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Icon(
                    imageVector = if (isReady) Icons.Rounded.BluetoothConnected else Icons.Rounded.Bluetooth,
                    contentDescription = null,
                    tint = if (isReady) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.size(18.dp),
                )
                Spacer(modifier = Modifier.width(8.dp))
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = if (isReady) {
                            "G15 蓝牙免提已就绪（${drv?.connectedDeviceName ?: "已连接手机"}）"
                        } else {
                            "G15 电话通道状态"
                        },
                        style = MaterialTheme.typography.labelLarge,
                        fontWeight = FontWeight.SemiBold,
                    )
                    Text(
                        text = uiState.statusDetail.ifBlank { "点击右侧刷新检查通道状态" },
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                IconButton(
                    onClick = onRefreshStatus,
                    enabled = !uiState.isLoadingStatus,
                    modifier = Modifier.size(32.dp),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.Refresh,
                        contentDescription = "刷新网关状态",
                        modifier = Modifier.size(18.dp),
                    )
                }
            }

            if (isBluez && !isReady && uiState.bridgeAvailable) {
                val pairable = drv?.pairable == true
                val remSecs = drv?.pairableRemainingSecs ?: 0
                FilledTonalButton(
                    onClick = onEnableBluetoothPairing,
                    enabled = !uiState.isPairingBluetooth && !pairable,
                    shape = FlPillShape,
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Icon(Icons.Rounded.Bluetooth, contentDescription = null, modifier = Modifier.size(16.dp))
                    Spacer(modifier = Modifier.width(6.dp))
                    Text(
                        text = if (pairable) {
                            "蓝牙可发现中（剩余 ${remSecs}s）· 请在手机蓝牙连接 ${drv?.adapterAlias ?: "Universal-Agent-G15"}"
                        } else {
                            "开启 G15 蓝牙配对窗口（60s 自动确认）"
                        },
                        style = MaterialTheme.typography.labelMedium,
                    )
                }
            }
        }
    }
}
