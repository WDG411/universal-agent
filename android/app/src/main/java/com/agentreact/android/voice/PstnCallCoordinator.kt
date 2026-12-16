package com.agentreact.android.voice

import com.agentreact.android.core.contacts.DeviceContactsRepository
import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.PstnCallPrepareRequest
import com.agentreact.android.core.network.PstnContactSaveRequest
import com.agentreact.android.core.network.PstnPersona
import com.agentreact.android.core.network.PstnPersonaSaveRequest
import com.agentreact.android.core.network.PstnTemplateSaveRequest
import com.agentreact.android.data.repository.PstnCallRepository
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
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
 * - 负责多套分身、快捷场景模板、联系人专属备注与最近通话列表加载与保存；
 * - 负责外呼 HITL 确认单（`prepare` -> `start`）；
 * - 驱动三方 LiveKit 房间实时双端字幕、耳语提词、一键「我来接管 / 交回 AI」、DTMF 分机按键与挂断归档回调。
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
                assetStatusMessage = null,
                error = null,
            )
        }
        refreshBridgeStatus()
        refreshAssets()
    }

    fun refreshAssets() {
        scope.launch {
            updateUi { it.copy(isLoadingPersona = true) }
            try {
                val personasDeferred = async { runCatching { repository.listPersonas() }.getOrDefault(emptyList()) }
                val templatesDeferred = async { runCatching { repository.listTemplates() }.getOrDefault(emptyList()) }
                val contactsDeferred = async { runCatching { repository.listContacts() }.getOrDefault(emptyList()) }
                val callsDeferred = async { runCatching { repository.listRecentCalls() }.getOrDefault(emptyList()) }

                val loadedPersonas = personasDeferred.await()
                val personas = if (loadedPersonas.isNotEmpty()) {
                    loadedPersonas
                } else {
                    val fallback = runCatching { repository.fetchPersona() }.getOrDefault(PstnPersona())
                    if (fallback.id != null || fallback.selfName.isNotBlank() || fallback.background.isNotBlank()) {
                        listOf(fallback)
                    } else {
                        emptyList()
                    }
                }
                val templates = templatesDeferred.await()
                val contacts = contactsDeferred.await()
                val calls = callsDeferred.await()

                updateUi { cur ->
                    val activePersona = personas.firstOrNull { it.id != null && it.id == cur.selectedPersonaId }
                        ?: personas.firstOrNull { it.isDefault }
                        ?: personas.firstOrNull()
                        ?: cur.persona
                    cur.copy(
                        isLoadingPersona = false,
                        personas = personas,
                        persona = activePersona,
                        selectedPersonaId = activePersona.id,
                        templates = templates,
                        contacts = contacts,
                        recentCalls = calls,
                    )
                }
            } catch (err: CancellationException) {
                throw err
            } catch (_: Exception) {
                updateUi { it.copy(isLoadingPersona = false) }
            }
        }
    }

    fun selectPersona(personaId: String?) {
        val target = _state.value.personas.firstOrNull { it.id == personaId } ?: return
        updateUi {
            it.copy(
                persona = target,
                selectedPersonaId = target.id,
                personaStatusMessage = null,
            )
        }
    }

    fun savePersona(
        id: String?,
        name: String,
        selfName: String,
        speakingStyle: String,
        background: String,
        isDefault: Boolean,
    ) {
        val prefs = prefsProvider()
        val cur = _state.value.persona
        scope.launch {
            updateUi { it.copy(isSavingPersona = true, personaStatusMessage = null, error = null) }
            try {
                val saved = repository.savePersona(
                    PstnPersonaSaveRequest(
                        id = id?.takeIf { it.isNotBlank() },
                        name = name.trim().ifBlank { "默认分身" },
                        selfName = selfName.trim(),
                        speakingStyle = speakingStyle.trim(),
                        background = background.trim(),
                        defaultVoiceId = prefs.selectedVoiceId.ifBlank { cur.defaultVoiceId },
                        defaultSpeed = prefs.speechSpeed,
                        isDefault = isDefault,
                    ),
                )
                val updatedList = runCatching { repository.listPersonas() }
                    .getOrDefault(
                        _state.value.personas
                            .filterNot { it.id != null && it.id == saved.id } + saved,
                    )
                updateUi {
                    it.copy(
                        isSavingPersona = false,
                        persona = saved,
                        personas = updatedList,
                        selectedPersonaId = saved.id,
                        personaStatusMessage = "分身「${saved.name}」已保存",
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

    fun deletePersona(id: String) {
        if (id.isBlank()) return
        scope.launch {
            updateUi { it.copy(isSavingPersona = true, personaStatusMessage = null, error = null) }
            try {
                repository.deletePersona(id)
                val remaining = runCatching { repository.listPersonas() }
                    .getOrDefault(_state.value.personas.filterNot { it.id == id })
                val nextActive = remaining.firstOrNull { it.isDefault }
                    ?: remaining.firstOrNull()
                    ?: PstnPersona()
                updateUi {
                    it.copy(
                        isSavingPersona = false,
                        personas = remaining,
                        persona = nextActive,
                        selectedPersonaId = nextActive.id,
                        personaStatusMessage = "已删除分身档案",
                    )
                }
            } catch (err: CancellationException) {
                throw err
            } catch (err: Exception) {
                updateUi {
                    it.copy(
                        isSavingPersona = false,
                        error = err.message ?: "删除分身档案失败",
                    )
                }
            }
        }
    }

    fun saveTemplate(
        title: String,
        objectiveTemplate: String,
        openingLineTemplate: String = "",
        extraContext: String = "",
        personaId: String? = null,
        id: String? = null,
    ) {
        val cleanTitle = title.trim()
        val cleanObj = objectiveTemplate.trim()
        if (cleanTitle.isEmpty() || cleanObj.isEmpty()) return
        scope.launch {
            updateUi { it.copy(isSavingAsset = true, assetStatusMessage = null, error = null) }
            try {
                val saved = repository.saveTemplate(
                    PstnTemplateSaveRequest(
                        id = id?.takeIf { it.isNotBlank() },
                        title = cleanTitle,
                        objectiveTemplate = cleanObj,
                        openingLineTemplate = openingLineTemplate.trim(),
                        extraContext = extraContext.trim(),
                        personaId = personaId?.takeIf { it.isNotBlank() },
                    ),
                )
                val updated = runCatching { repository.listTemplates() }
                    .getOrDefault((listOf(saved) + _state.value.templates).distinctBy { it.id })
                updateUi {
                    it.copy(
                        isSavingAsset = false,
                        templates = updated,
                        assetStatusMessage = "已保存场景模板「${saved.title}」",
                    )
                }
            } catch (err: CancellationException) {
                throw err
            } catch (err: Exception) {
                updateUi {
                    it.copy(
                        isSavingAsset = false,
                        error = err.message ?: "保存场景模板失败",
                    )
                }
            }
        }
    }

    fun deleteTemplate(id: String) {
        if (id.isBlank()) return
        scope.launch {
            updateUi { it.copy(isSavingAsset = true, assetStatusMessage = null, error = null) }
            try {
                repository.deleteTemplate(id)
                updateUi {
                    it.copy(
                        isSavingAsset = false,
                        templates = it.templates.filterNot { t -> t.id == id },
                        assetStatusMessage = "已删除模板",
                    )
                }
            } catch (err: CancellationException) {
                throw err
            } catch (err: Exception) {
                updateUi {
                    it.copy(
                        isSavingAsset = false,
                        error = err.message ?: "删除模板失败",
                    )
                }
            }
        }
    }

    fun saveContactNote(
        displayName: String,
        phoneNumber: String,
        relationship: String,
        notes: String,
        preferredPersonaId: String? = null,
        id: String? = null,
    ) {
        val cleanPhone = DeviceContactsRepository.normalizePhoneForDial(phoneNumber)
        val cleanName = displayName.trim().ifBlank { cleanPhone }
        if (cleanPhone.isEmpty()) return
        scope.launch {
            updateUi { it.copy(isSavingAsset = true, assetStatusMessage = null, error = null) }
            try {
                val saved = repository.saveContact(
                    PstnContactSaveRequest(
                        id = id?.takeIf { it.isNotBlank() },
                        displayName = cleanName,
                        phoneNumber = cleanPhone,
                        relationship = relationship.trim(),
                        preferredPersonaId = preferredPersonaId?.takeIf { it.isNotBlank() },
                        notes = notes.trim(),
                    ),
                )
                val updated = runCatching { repository.listContacts() }
                    .getOrDefault(
                        listOf(saved) + _state.value.contacts.filterNot { it.phoneNumber == saved.phoneNumber },
                    )
                updateUi {
                    it.copy(
                        isSavingAsset = false,
                        contacts = updated,
                        assetStatusMessage = "已保存「${saved.displayName}」专属备注，呼叫时自动生效",
                    )
                }
            } catch (err: CancellationException) {
                throw err
            } catch (err: Exception) {
                updateUi {
                    it.copy(
                        isSavingAsset = false,
                        error = err.message ?: "保存联系人备注失败",
                    )
                }
            }
        }
    }

    fun deleteContact(id: String) {
        if (id.isBlank()) return
        scope.launch {
            updateUi { it.copy(isSavingAsset = true, assetStatusMessage = null, error = null) }
            try {
                repository.deleteContact(id)
                updateUi {
                    it.copy(
                        isSavingAsset = false,
                        contacts = it.contacts.filterNot { c -> c.id == id },
                        assetStatusMessage = "已删除常用联系人",
                    )
                }
            } catch (err: CancellationException) {
                throw err
            } catch (err: Exception) {
                updateUi {
                    it.copy(
                        isSavingAsset = false,
                        error = err.message ?: "删除联系人失败",
                    )
                }
            }
        }
    }

    fun clearFeedbackMessages() {
        updateUi {
            it.copy(
                personaStatusMessage = null,
                assetStatusMessage = null,
                error = null,
            )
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
                        isSendingWhisper = false,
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
                isSendingWhisper = false,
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
