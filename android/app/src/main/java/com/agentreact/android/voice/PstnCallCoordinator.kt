package com.agentreact.android.voice

import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.PstnCallPrepareRequest
import com.agentreact.android.core.network.PstnPersonaSaveRequest
import com.agentreact.android.data.repository.PstnCallRepository
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/**
 * AI 代打电话全生命周期协调器（仅管协程与网络副作用；纯状态归约委托给 [PstnCallStateReducer]）：
 * - 负责通道状态按需查询与蓝牙 60 秒自动确认配对倒计时；
 * - 负责外呼 HITL 确认单（`prepare` -> `start`）；
 * - 驱动三方 LiveKit 房间实时双端字幕、一键「我来接管 / 交回 AI」、DTMF 分机按键与挂断归档回调。
 */
class PstnCallCoordinator(
    private val repository: PstnCallRepository,
    private val observerTransport: PstnObserverTransport,
    private val prefsProvider: () -> AppPreferences,
    private val onCallArchived: (threadId: String?) -> Unit = {},
    dispatcher: CoroutineDispatcher = Dispatchers.Main.immediate,
) {
    private val scope = CoroutineScope(SupervisorJob() + dispatcher)
    private val _state = MutableStateFlow(PstnMonitorUiState())
    val state: StateFlow<PstnMonitorUiState> = _state.asStateFlow()

    private var reducerState = PstnReducerState(ui = _state.value)
    private var pairCountdownJob: Job? = null
    private var callTimerJob: Job? = null

    fun openSetupSheet(
        contactName: String = "",
        phoneNumber: String = "",
        objective: String = "",
    ) {
        updateUi {
            it.copy(
                showSetupSheet = true,
                prefillContactName = contactName,
                prefillPhoneNumber = phoneNumber,
                prefillObjective = objective,
                personaStatusMessage = null,
                error = null,
            )
        }
        refreshBridgeStatus()
        refreshPersona()
    }

    fun refreshPersona() {
        scope.launch {
            updateUi { it.copy(isLoadingPersona = true) }
            try {
                val persona = repository.fetchPersona()
                updateUi {
                    it.copy(
                        isLoadingPersona = false,
                        persona = persona,
                    )
                }
            } catch (err: CancellationException) {
                throw err
            } catch (_: Exception) {
                updateUi { it.copy(isLoadingPersona = false) }
            }
        }
    }

    fun savePersona(
        selfName: String,
        speakingStyle: String,
        background: String,
    ) {
        val prefs = prefsProvider()
        val cur = _state.value.persona
        scope.launch {
            updateUi { it.copy(isSavingPersona = true, personaStatusMessage = null, error = null) }
            try {
                val saved = repository.savePersona(
                    PstnPersonaSaveRequest(
                        name = cur.name.ifBlank { "默认分身" },
                        selfName = selfName.trim(),
                        speakingStyle = speakingStyle.trim(),
                        background = background.trim(),
                        defaultVoiceId = prefs.selectedVoiceId.ifBlank { cur.defaultVoiceId },
                        defaultSpeed = prefs.speechSpeed,
                    ),
                )
                updateUi {
                    it.copy(
                        isSavingPersona = false,
                        persona = saved,
                        personaStatusMessage = "分身档案已保存，下次拨号生效",
                    )
                }
            } catch (err: CancellationException) {
                throw err
            } catch (err: Exception) {
                updateUi {
                    it.copy(
                        isSavingPersona = false,
                        error = err.message ?: "保存分身档案失败",
                    )
                }
            }
        }
    }

    fun closeSetupSheet() {
        updateUi {
            it.copy(
                showSetupSheet = false,
                pendingProposal = null,
                error = null,
            )
        }
    }

    fun clearProposal() {
        updateUi { it.copy(pendingProposal = null, error = null) }
    }

    fun clearError() {
        updateUi { it.copy(error = null) }
    }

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

    fun prepareCall(
        phoneNumber: String,
        contactName: String,
        objective: String,
        extraContext: String?,
        openingLine: String?,
        threadId: String?,
    ) {
        val prefs = prefsProvider()
        val voiceId = prefs.selectedVoiceId.takeIf { it.isNotBlank() }
        scope.launch {
            updateUi { it.copy(isPreparing = true, error = null) }
            try {
                val proposal = repository.prepareCall(
                    PstnCallPrepareRequest(
                        phoneNumber = phoneNumber.trim(),
                        contactName = contactName.trim(),
                        objective = objective.trim(),
                        extraContext = extraContext?.trim()?.takeIf { it.isNotEmpty() },
                        openingLine = openingLine?.trim()?.takeIf { it.isNotEmpty() },
                        voiceId = voiceId,
                        speed = prefs.speechSpeed,
                        threadId = threadId,
                    ),
                )
                updateUi {
                    it.copy(
                        isPreparing = false,
                        pendingProposal = proposal,
                        error = null,
                    )
                }
            } catch (err: CancellationException) {
                throw err
            } catch (err: Exception) {
                updateUi {
                    it.copy(
                        isPreparing = false,
                        error = err.message ?: "生成外呼确认单失败",
                    )
                }
            }
        }
    }

    fun confirmAndStartCall(
        objectiveOverride: String? = null,
        openingLineOverride: String? = null,
        extraContextOverride: String? = null,
    ) {
        val proposal = _state.value.pendingProposal ?: return
        scope.launch {
            updateUi { it.copy(isStartingCall = true, error = null) }
            try {
                val started = repository.startCall(
                    proposalId = proposal.proposalId,
                    objectiveOverride = objectiveOverride,
                    openingLineOverride = openingLineOverride,
                    extraContextOverride = extraContextOverride,
                )
                reducerState = PstnReducerState(
                    ui = _state.value.copy(
                        isStartingCall = false,
                        showSetupSheet = false,
                        pendingProposal = null,
                        activeCallId = started.callId,
                        activeThreadId = started.threadId,
                        phoneNumber = started.phoneNumber,
                        contactName = started.contactName,
                        objective = started.objective,
                        openingLine = started.openingLine,
                        driverKind = started.driver,
                        callPhase = "dialing",
                        endReason = "",
                        humanTakeover = false,
                        elapsedSeconds = 0,
                        captions = emptyList(),
                        dtmfHistory = emptyList(),
                        error = null,
                    ),
                )
                _state.value = reducerState.ui
                observerTransport.connect(
                    livekitUrl = started.livekitUrl,
                    token = started.token,
                    driverKind = started.driver,
                    onEvent = { ev ->
                        scope.launch { handleObserverEvent(ev) }
                    },
                )
            } catch (err: CancellationException) {
                throw err
            } catch (err: Exception) {
                updateUi {
                    it.copy(
                        isStartingCall = false,
                        error = err.message ?: "发起代打电话失败",
                    )
                }
            }
        }
    }

    fun toggleHumanTakeover() {
        val snap = _state.value
        val callId = snap.activeCallId ?: return
        if (PstnCallStateReducer.isTerminalPhase(snap.callPhase)) return
        val nextActive = !snap.humanTakeover
        scope.launch {
            try {
                repository.setTakeover(callId, nextActive)
                observerTransport.sendTakeover(nextActive)
                updateUi {
                    it.copy(
                        humanTakeover = nextActive,
                        callPhase = if (nextActive) "human_takeover" else "active",
                        error = null,
                    )
                }
            } catch (err: CancellationException) {
                throw err
            } catch (err: Exception) {
                updateUi { it.copy(error = err.message ?: "切换接管状态失败") }
            }
        }
    }

    fun sendDtmfDigit(digit: String) {
        val snap = _state.value
        val callId = snap.activeCallId ?: return
        if (PstnCallStateReducer.isTerminalPhase(snap.callPhase)) return
        scope.launch {
            try {
                repository.sendDtmf(callId, digit)
                observerTransport.sendDtmf(digit)
            } catch (err: CancellationException) {
                throw err
            } catch (err: Exception) {
                updateUi { it.copy(error = err.message ?: "发送按键失败") }
            }
        }
    }

    fun hangUpCall() {
        val snap = _state.value
        val callId = snap.activeCallId ?: return
        val threadId = snap.activeThreadId
        scope.launch {
            runCatching { repository.hangupCall(callId) }
            observerTransport.sendHangup("user_hangup")
            finishCallOverlay(threadId, "ended", PstnCallStateReducer.humanizeEndReason("user_hangup"))
        }
    }

    fun dismissEndedOverlay() {
        val threadId = _state.value.activeThreadId
        callTimerJob?.cancel()
        observerTransport.close()
        reducerState = reducerState.copy(
            ui = _state.value.copy(
                activeCallId = null,
                callPhase = "idle",
                humanTakeover = false,
                error = null,
            ),
            pendingAssistantText = "",
        )
        _state.value = reducerState.ui
        onCallArchived(threadId)
    }

    private fun handleObserverEvent(ev: PstnObserverEvent) {
        val res = PstnCallStateReducer.reduce(
            current = reducerState.copy(ui = _state.value),
            event = ev,
            timerRunning = callTimerJob?.isActive == true,
        )
        reducerState = res.state
        _state.value = res.state.ui
        when (res.effect) {
            PstnReducerEffect.NONE -> Unit
            PstnReducerEffect.START_CALL_TIMER -> startCallTimer()
            PstnReducerEffect.FINISH_CALL_OVERLAY -> {
                callTimerJob?.cancel()
                observerTransport.close()
                onCallArchived(_state.value.activeThreadId)
            }
        }
    }

    private fun updateUi(transform: (PstnMonitorUiState) -> PstnMonitorUiState) {
        _state.update { cur ->
            val next = transform(cur)
            reducerState = reducerState.copy(ui = next)
            next
        }
    }

    private fun startCallTimer() {
        callTimerJob?.cancel()
        callTimerJob = scope.launch {
            while (true) {
                delay(1000L)
                updateUi { it.copy(elapsedSeconds = it.elapsedSeconds + 1) }
            }
        }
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

    private fun finishCallOverlay(threadId: String?, finalPhase: String, reason: String) {
        callTimerJob?.cancel()
        observerTransport.close()
        reducerState = reducerState.copy(
            ui = _state.value.copy(
                callPhase = finalPhase,
                endReason = reason,
                humanTakeover = false,
            ),
            pendingAssistantText = "",
        )
        _state.value = reducerState.ui
        onCallArchived(threadId)
    }

    fun release() {
        pairCountdownJob?.cancel()
        callTimerJob?.cancel()
        observerTransport.close()
        scope.cancel()
    }
}
