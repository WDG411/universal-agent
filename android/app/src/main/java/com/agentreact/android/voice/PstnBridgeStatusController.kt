package com.agentreact.android.voice

import com.agentreact.android.data.repository.PstnCallRepository
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * PSTN 硬件通道与蓝牙配对状态控制器（从 [PstnCallCoordinator] 解耦）：
 * 负责查询通道健康状态、开启 60 秒蓝牙自动配对窗口及本地倒计时刷新。
 */
internal class PstnBridgeStatusController(
    private val repository: PstnCallRepository,
    private val scope: CoroutineScope,
    private val updateUi: ((PstnMonitorUiState) -> PstnMonitorUiState) -> Unit,
) {
    private var pairCountdownJob: Job? = null

    fun refreshBridgeStatus() {
        scope.launch {
            updateUi { it.copy(isLoadingStatus = true) }
            val resp = repository.fetchStatus()
            updateUi {
                it.copy(
                    isLoadingStatus = false,
                    featureSupported = resp.featureSupported,
                    bridgeAvailable = resp.available,
                    driverStatus = resp.driver,
                    statusDetail = resp.driver?.detail
                        ?: resp.detail
                        ?: if (resp.available) "电话网关已就绪" else "电话网关暂不可达",
                )
            }
            val rem = resp.driver?.pairableRemainingSecs ?: 0
            if (rem > 0) {
                startLocalPairCountdown(rem)
            }
        }
    }

    fun enableBluetoothPairing(durationSecs: Int = 60) {
        scope.launch {
            updateUi { it.copy(isPairingBluetooth = true, error = null) }
            try {
                val status = repository.setBluetoothPairable(enabled = true, durationSecs = durationSecs)
                updateUi {
                    it.copy(
                        isPairingBluetooth = false,
                        bridgeAvailable = true,
                        driverStatus = status,
                        statusDetail = status.detail,
                    )
                }
                startLocalPairCountdown(status.pairableRemainingSecs.takeIf { s -> s > 0 } ?: durationSecs)
            } catch (err: CancellationException) {
                throw err
            } catch (err: Exception) {
                updateUi {
                    it.copy(
                        isPairingBluetooth = false,
                        error = err.message ?: "开启蓝牙配对失败",
                    )
                }
            }
        }
    }

    fun cancel() {
        pairCountdownJob?.cancel()
        pairCountdownJob = null
    }

    private fun startLocalPairCountdown(initialSecs: Int) {
        pairCountdownJob?.cancel()
        pairCountdownJob = scope.launch {
            var rem = initialSecs
            while (rem > 0) {
                delay(1000L)
                rem -= 1
                updateUi { cur ->
                    val prevDrv = cur.driverStatus
                    if (prevDrv == null || prevDrv.ready) {
                        cur
                    } else {
                        cur.copy(
                            driverStatus = prevDrv.copy(
                                pairable = rem > 0,
                                pairableRemainingSecs = rem,
                            ),
                        )
                    }
                }
            }
            refreshBridgeStatus()
        }
    }
}
