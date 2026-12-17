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
import java.util.Base64

/**
 * AI 代打电话全生命周期协调器（仅编排通话与草稿状态）：
 * - 个人资产 CRUD 委托给 [PstnAssetsController]；
 * - 蓝牙 / 硬件通道状态与配对倒计时委托给 [PstnBridgeStatusController]；
 * - 纯状态归约委托给 [PstnCallStateReducer]；
 * - 自身专注草稿持久化、外呼 HITL 确认单（`prepare` -> `start`）与三方通话控制。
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
    private var callTimerJob: Job? = null

    private val assetsController = PstnAssetsController(
        repository = repository,
        scope = scope,
        prefsProvider = prefsProvider,
        currentState = { _state.value },
        updateUi = ::updateUi,
    )

    private val bridgeController = PstnBridgeStatusController(
        repository = repository,
        scope = scope,
        updateUi = ::updateUi,
    )

    fun openSetupSheet(
        contactName: String = "",
        phoneNumber: String = "",
        objective: String = "",
    ) {
        updateUi { cur ->
            val hasExplicitPrefill = contactName.isNotBlank() ||
                phoneNumber.isNotBlank() ||
                objective.isNotBlank()
            val nextDraft = if (hasExplicitPrefill) {
                cur.setupDraft.copy(
                    contactName = contactName.ifBlank { cur.setupDraft.contactName },
                    phoneNumber = phoneNumber.ifBlank { cur.setupDraft.phoneNumber },
                    objective = objective.ifBlank { cur.setupDraft.objective },
                )
            } else {
                cur.setupDraft
            }
            val phoneChanged = phoneNumber.isNotBlank() &&
                phoneNumber.trim() != cur.setupDraft.phoneNumber.trim()
            cur.copy(
                showSetupSheet = true,
                prefillContactName = nextDraft.contactName,
                prefillPhoneNumber = nextDraft.phoneNumber,
                prefillObjective = nextDraft.objective,
                setupDraft = nextDraft,
                pendingProposal = if (phoneChanged) null else cur.pendingProposal,
                personaStatusMessage = null,
                assetStatusMessage = null,
                error = null,
            )
        }
        refreshBridgeStatus()
        refreshAssets()
    }

    fun updateSetupDraft(transform: (PstnSetupDraft) -> PstnSetupDraft) {
        updateUi { cur ->
            val next = transform(cur.setupDraft)
            cur.copy(
                setupDraft = next,
                prefillContactName = next.contactName,
                prefillPhoneNumber = next.phoneNumber,
                prefillObjective = next.objective,
            )
        }
    }

    fun clearSetupDraft() {
        updateUi {
            it.copy(
                prefillContactName = "",
                prefillPhoneNumber = "",
                prefillObjective = "",
                setupDraft = PstnSetupDraft(),
                pendingProposal = null,
                error = null,
            )
        }
    }

    fun closeSetupSheet(clearDraft: Boolean = false) {
        updateUi { cur ->
            if (clearDraft) {
                cur.copy(
                    showSetupSheet = false,
                    prefillContactName = "",
                    prefillPhoneNumber = "",
                    prefillObjective = "",
                    setupDraft = PstnSetupDraft(),
                    pendingProposal = null,
                    error = null,
                )
            } else {
                cur.copy(
                    showSetupSheet = false,
                    error = null,
                )
            }
        }
    }

    fun refreshAssets() = assetsController.refreshAssets()

    fun selectPersona(personaId: String?) = assetsController.selectPersona(personaId)

    fun savePersona(
        id: String?,
        name: String,
        selfName: String,
        speakingStyle: String,
        background: String,
        isDefault: Boolean,
    ) = assetsController.savePersona(id, name, selfName, speakingStyle, background, isDefault)

    fun deletePersona(id: String) = assetsController.deletePersona(id)

    fun saveTemplate(
        title: String,
        objectiveTemplate: String,
        openingLineTemplate: String = "",
        extraContext: String = "",
        personaId: String? = null,
        id: String? = null,
    ) = assetsController.saveTemplate(
        title = title,
        objectiveTemplate = objectiveTemplate,
        openingLineTemplate = openingLineTemplate,
        extraContext = extraContext,
        personaId = personaId,
        id = id,
    )

    fun deleteTemplate(id: String) = assetsController.deleteTemplate(id)

    fun saveContactNote(
        displayName: String,
        phoneNumber: String,
        relationship: String,
        notes: String,
        preferredPersonaId: String? = null,
        id: String? = null,
        nickname: String = "",
        profileBackground: String = "",
        communicationTips: String = "",
    ) = assetsController.saveContactNote(
        displayName = displayName,
        phoneNumber = phoneNumber,
        relationship = relationship,
        notes = notes,
        preferredPersonaId = preferredPersonaId,
        id = id,
        nickname = nickname,
        profileBackground = profileBackground,
        communicationTips = communicationTips,
    )

    fun deleteContact(id: String) = assetsController.deleteContact(id)

    fun refreshBridgeStatus() = bridgeController.refreshBridgeStatus()

    fun enableBluetoothPairing(durationSecs: Int = 60) = bridgeController.enableBluetoothPairing(durationSecs)

    fun clearFeedbackMessages() {
        updateUi {
            it.copy(
                personaStatusMessage = null,
                assetStatusMessage = null,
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

    fun prepareCall(
        phoneNumber: String,
        contactName: String,
        objective: String,
        extraContext: String?,
        openingLine: String?,
        threadId: String?,
        personaId: String? = null,
    ) {
        val prefs = prefsProvider()
        val voiceId = prefs.selectedVoiceId.takeIf { it.isNotBlank() }
        val effectivePersonaId = personaId?.takeIf { it.isNotBlank() } ?: _state.value.selectedPersonaId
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
                        personaId = effectivePersonaId,
                    ),
                )
                updateUi {
                    it.copy(
                        isPreparing = false,
                        pendingProposal = proposal,
                        setupDraft = it.setupDraft.copy(
                            proposalObjective = proposal.objective,
                            proposalOpeningLine = proposal.openingLine,
                            proposalExtraContext = proposal.extraContext,
                        ),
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
                val useRemoteControl = _state.value.remoteControlMode || started.driver != "bluez_hfp"
                val initialMonitorAudio = _state.value.monitorAudioEnabled || useRemoteControl
                reducerState = PstnReducerState(
                    ui = _state.value.copy(
                        isStartingCall = false,
                        showSetupSheet = false,
                        prefillContactName = "",
                        prefillPhoneNumber = "",
                        prefillObjective = "",
                        setupDraft = PstnSetupDraft(),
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
                        monitorAudioEnabled = initialMonitorAudio,
                        remoteControlMode = useRemoteControl,
                        isSendingWhisper = false,
                        isTranscribingWhisper = false,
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
                    initialListenAudio = initialMonitorAudio,
                    remoteControlMode = useRemoteControl,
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

    fun toggleMonitorAudio() {
        val snap = _state.value
        if (snap.activeCallId == null || PstnCallStateReducer.isTerminalPhase(snap.callPhase)) return
        val nextEnabled = !snap.monitorAudioEnabled
        observerTransport.setMonitorAudioEnabled(nextEnabled)
        updateUi { it.copy(monitorAudioEnabled = nextEnabled) }
    }

    fun toggleRemoteControlMode() {
        val snap = _state.value
        if (snap.activeCallId == null || PstnCallStateReducer.isTerminalPhase(snap.callPhase)) return
        if (snap.humanTakeover) {
            updateUi { it.copy(error = "接管通话中暂不支持切换模式，请先交回 AI") }
            return
        }
        val nextRemote = !snap.remoteControlMode
        val nextMonitorAudio = if (nextRemote) true else snap.monitorAudioEnabled
        observerTransport.setRemoteControlMode(nextRemote)
        observerTransport.setMonitorAudioEnabled(nextMonitorAudio)
        updateUi {
            it.copy(
                remoteControlMode = nextRemote,
                monitorAudioEnabled = nextMonitorAudio,
                error = null,
            )
        }
    }

    fun toggleHumanTakeover() {
        val snap = _state.value
        val callId = snap.activeCallId ?: return
        if (PstnCallStateReducer.isTerminalPhase(snap.callPhase)) return
        val nextActive = !snap.humanTakeover
        val releaseSco = !snap.remoteControlMode && snap.driverKind == "bluez_hfp"
        scope.launch {
            try {
                repository.setTakeover(callId, nextActive, releaseSco = releaseSco)
                observerTransport.sendTakeover(nextActive, releaseSco = releaseSco)
                updateUi {
                    it.copy(
                        humanTakeover = nextActive,
                        callPhase = if (nextActive) "human_takeover" else "active",
                        monitorAudioEnabled = if (nextActive && !releaseSco) true else it.monitorAudioEnabled,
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

    fun sendWhisperHint(text: String, speakNow: Boolean) {
        val snap = _state.value
        val callId = snap.activeCallId ?: return
        if (PstnCallStateReducer.isTerminalPhase(snap.callPhase) || snap.humanTakeover) return
        val clean = text.trim()
        if (clean.isEmpty()) return
        scope.launch {
            updateUi { it.copy(isSendingWhisper = true, error = null) }
            try {
                // 优先走网关持久化并经 pstn-bridge 广播进房间，避免与端侧 DataChannel 双重投递；
                // 若 HTTP 不可达则降级直发 DataChannel。
                try {
                    repository.sendWhisper(callId, clean, speakNow)
                } catch (_: Exception) {
                    observerTransport.sendWhisper(clean, speakNow)
                }
                updateUi { it.copy(isSendingWhisper = false, error = null) }
            } catch (err: CancellationException) {
                throw err
            } catch (err: Exception) {
                updateUi {
                    it.copy(
                        isSendingWhisper = false,
                        error = err.message ?: "发送耳语提词失败",
                    )
                }
            }
        }
    }

    fun transcribeWhisperPcm16k(
        pcm16kBytes: ByteArray,
        speakNow: Boolean,
        onDraftText: (String) -> Unit,
    ) {
        val snap = _state.value
        if (snap.activeCallId == null || PstnCallStateReducer.isTerminalPhase(snap.callPhase) || snap.humanTakeover) {
            return
        }
        if (pcm16kBytes.isEmpty()) return
        scope.launch {
            updateUi { it.copy(isTranscribingWhisper = true, error = null) }
            try {
                val base64Pcm = Base64.getEncoder().encodeToString(pcm16kBytes)
                val resp = repository.transcribePcm16k(base64Pcm)
                val recognized = resp.text.trim()
                updateUi { it.copy(isTranscribingWhisper = false) }
                if (recognized.isEmpty()) {
                    updateUi { it.copy(error = "未识别到清晰语音，请再说一次") }
                    return@launch
                }
                if (speakNow) {
                    sendWhisperHint(recognized, speakNow = true)
                } else {
                    onDraftText(recognized)
                }
            } catch (err: CancellationException) {
                throw err
            } catch (err: Exception) {
                updateUi {
                    it.copy(
                        isTranscribingWhisper = false,
                        error = err.message ?: "耳语语音转写失败",
                    )
                }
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
                isSendingWhisper = false,
                isTranscribingWhisper = false,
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

    private fun finishCallOverlay(threadId: String?, finalPhase: String, reason: String) {
        callTimerJob?.cancel()
        observerTransport.close()
        reducerState = reducerState.copy(
            ui = _state.value.copy(
                callPhase = finalPhase,
                endReason = reason,
                humanTakeover = false,
                isSendingWhisper = false,
                isTranscribingWhisper = false,
            ),
            pendingAssistantText = "",
        )
        _state.value = reducerState.ui
        onCallArchived(threadId)
    }

    fun release() {
        bridgeController.cancel()
        callTimerJob?.cancel()
        observerTransport.close()
        scope.cancel()
    }
}
