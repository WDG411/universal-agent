package com.agentreact.android.voice

import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.PstnCallPrepareRequest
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
import java.util.concurrent.atomic.AtomicLong

/**
 * AI 代打电话全生命周期状态协调器：
 * - 负责蓝牙 HFP 状态按需查询与 60 秒自动确认配对倒计时；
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
    private val captionSeq = AtomicLong(1L)

    private val _state = MutableStateFlow(PstnMonitorUiState())
    val state: StateFlow<PstnMonitorUiState> = _state.asStateFlow()

    private var pairCountdownJob: Job? = null
    private var callTimerJob: Job? = null
    private var currentAssistantBuf = StringBuilder()

    fun openSetupSheet(
        contactName: String = "",
        phoneNumber: String = "",
        objective: String = "",
    ) {
        _state.update {
            it.copy(
                showSetupSheet = true,
                prefillContactName = contactName,
                prefillPhoneNumber = phoneNumber,
                prefillObjective = objective,
                error = null,
            )
        }
        refreshBridgeStatus()
    }

    fun closeSetupSheet() {
        _state.update {
            it.copy(
                showSetupSheet = false,
                pendingProposal = null,
                error = null,
            )
        }
    }

    fun clearProposal() {
        _state.update { it.copy(pendingProposal = null, error = null) }
    }

    fun clearError() {
        _state.update { it.copy(error = null) }
    }

    fun refreshBridgeStatus() {
        scope.launch {
            _state.update { it.copy(isLoadingStatus = true) }
            val resp = repository.fetchStatus()
            _state.update {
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
            _state.update { it.copy(isPairingBluetooth = true, error = null) }
            try {
                val status = repository.setBluetoothPairable(enabled = true, durationSecs = durationSecs)
                _state.update {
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
                _state.update {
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
        openingLine: String?,
        threadId: String?,
    ) {
        val prefs = prefsProvider()
        val voiceId = prefs.selectedVoiceId.takeIf { it.isNotBlank() }
        scope.launch {
            _state.update { it.copy(isPreparing = true, error = null) }
            try {
                val proposal = repository.prepareCall(
                    PstnCallPrepareRequest(
                        phoneNumber = phoneNumber.trim(),
                        contactName = contactName.trim(),
                        objective = objective.trim(),
                        openingLine = openingLine?.trim()?.takeIf { it.isNotEmpty() },
                        voiceId = voiceId,
                        speed = prefs.speechSpeed,
                        threadId = threadId,
                    ),
                )
                _state.update {
                    it.copy(
                        isPreparing = false,
                        pendingProposal = proposal,
                        error = null,
                    )
                }
            } catch (err: CancellationException) {
                throw err
            } catch (err: Exception) {
                _state.update {
                    it.copy(
                        isPreparing = false,
                        error = err.message ?: "生成外呼确认单失败",
                    )
                }
            }
        }
    }

    fun confirmAndStartCall(objectiveOverride: String? = null) {
        val proposal = _state.value.pendingProposal ?: return
        scope.launch {
            _state.update { it.copy(isStartingCall = true, error = null) }
            try {
                val started = repository.startCall(
                    proposalId = proposal.proposalId,
                    objectiveOverride = objectiveOverride,
                )
                currentAssistantBuf = StringBuilder()
                _state.update {
                    it.copy(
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
                    )
                }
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
                _state.update {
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
        val nextActive = !snap.humanTakeover
        scope.launch {
            try {
                repository.setTakeover(callId, nextActive)
                observerTransport.sendTakeover(nextActive)
                _state.update {
                    it.copy(
                        humanTakeover = nextActive,
                        callPhase = if (nextActive) "human_takeover" else "active",
                        error = null,
                    )
                }
            } catch (err: CancellationException) {
                throw err
            } catch (err: Exception) {
                _state.update { it.copy(error = err.message ?: "切换接管状态失败") }
            }
        }
    }

    fun sendDtmfDigit(digit: String) {
        val callId = _state.value.activeCallId ?: return
        scope.launch {
            try {
                repository.sendDtmf(callId, digit)
                observerTransport.sendDtmf(digit)
            } catch (err: CancellationException) {
                throw err
            } catch (err: Exception) {
                _state.update { it.copy(error = err.message ?: "发送按键失败") }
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
            finishCallOverlay(threadId, "ended", "机主主动挂断")
        }
    }

    fun dismissEndedOverlay() {
        val threadId = _state.value.activeThreadId
        callTimerJob?.cancel()
        observerTransport.close()
        _state.update {
            it.copy(
                activeCallId = null,
                callPhase = "idle",
                humanTakeover = false,
                error = null,
            )
        }
        onCallArchived(threadId)
    }

    private fun handleObserverEvent(ev: PstnObserverEvent) {
        when (ev) {
            is PstnObserverEvent.Connected -> Unit
            is PstnObserverEvent.Disconnected -> {
                val phase = _state.value.callPhase
                if (phase != "ended" && phase != "failed" && phase != "idle") {
                    finishCallOverlay(_state.value.activeThreadId, "ended", ev.reason ?: "连接已结束")
                }
            }
            is PstnObserverEvent.CallStateChanged -> {
                val st = ev.state
                if (st == "active" && callTimerJob?.isActive != true) {
                    startCallTimer()
                }
                if (st == "ended" || st == "failed") {
                    finishCallOverlay(_state.value.activeThreadId, st, ev.reason)
                } else {
                    _state.update {
                        it.copy(
                            callPhase = st,
                            humanTakeover = st == "human_takeover",
                        )
                    }
                }
            }
            is PstnObserverEvent.DtmfSent -> {
                _state.update {
                    it.copy(dtmfHistory = (it.dtmfHistory + ev.digit).takeLast(12))
                }
            }
            is PstnObserverEvent.RemoteTranscript -> {
                flushAssistantBufferIfNeeded()
                appendCaption(isAi = false, text = ev.text)
            }
            is PstnObserverEvent.AssistantToken -> {
                currentAssistantBuf.append(ev.delta)
                val liveText = currentAssistantBuf.toString()
                _state.update { cur ->
                    val list = cur.captions.toMutableList()
                    val last = list.lastOrNull()
                    if (last != null && last.isAi && last.id < 0L) {
                        list[list.lastIndex] = last.copy(text = liveText)
                    } else {
                        list.add(PstnCaptionLine(id = -captionSeq.getAndIncrement(), isAi = true, text = liveText))
                    }
                    cur.copy(captions = list.takeLast(40))
                }
            }
            is PstnObserverEvent.TurnStart -> {
                currentAssistantBuf = StringBuilder()
            }
            is PstnObserverEvent.TurnDone -> {
                flushAssistantBufferIfNeeded()
            }
            is PstnObserverEvent.HardCancel -> {
                flushAssistantBufferIfNeeded()
            }
            is PstnObserverEvent.Error -> {
                _state.update { it.copy(error = ev.message) }
            }
        }
    }

    private fun flushAssistantBufferIfNeeded() {
        val text = currentAssistantBuf.toString().trim()
        currentAssistantBuf = StringBuilder()
        if (text.isEmpty()) return
        _state.update { cur ->
            val list = cur.captions.toMutableList()
            val last = list.lastOrNull()
            if (last != null && last.isAi && last.id < 0L) {
                list[list.lastIndex] = last.copy(id = captionSeq.getAndIncrement(), text = text)
            } else {
                list.add(PstnCaptionLine(id = captionSeq.getAndIncrement(), isAi = true, text = text))
            }
            cur.copy(captions = list.takeLast(40))
        }
    }

    private fun appendCaption(isAi: Boolean, text: String) {
        val clean = text.trim()
        if (clean.isEmpty()) return
        _state.update { cur ->
            val next = cur.captions + PstnCaptionLine(
                id = captionSeq.getAndIncrement(),
                isAi = isAi,
                text = clean,
            )
            cur.copy(captions = next.takeLast(40))
        }
    }

    private fun startCallTimer() {
        callTimerJob?.cancel()
        callTimerJob = scope.launch {
            while (true) {
                delay(1000L)
                _state.update { it.copy(elapsedSeconds = it.elapsedSeconds + 1) }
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
                _state.update { cur ->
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
        _state.update {
            it.copy(
                callPhase = finalPhase,
                endReason = reason,
                humanTakeover = false,
            )
        }
        onCallArchived(threadId)
    }

    fun release() {
        pairCountdownJob?.cancel()
        callTimerJob?.cancel()
        observerTransport.close()
        scope.cancel()
    }
}
