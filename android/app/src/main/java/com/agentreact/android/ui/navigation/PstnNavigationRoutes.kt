package com.agentreact.android.ui.navigation

import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.ui.theme.LocalAppFeedback
import com.agentreact.android.ui.voice.PstnCallMonitorOverlay
import com.agentreact.android.ui.voice.PstnCallSetupSheet

@Composable
internal fun PstnSetupSheetRoute(
    viewModel: AppShellViewModel,
    prefs: AppPreferences,
) {
    val pstnState by viewModel.pstnCoordinator.state.collectAsState()
    val sessionState by viewModel.sessionCoordinator.state.collectAsState()
    val activeThreadId = viewModel.chatViewModel.state.value.activeThreadId
    val activeVoiceLabel = rememberActiveVoiceLabel(prefs, sessionState.voiceConfig)
    val appFeedback = LocalAppFeedback.current

    PstnCallSetupSheet(
        uiState = pstnState,
        contactsRepository = viewModel.contactsRepository,
        voiceLabel = activeVoiceLabel,
        activeThreadId = activeThreadId,
        onRefreshStatus = viewModel.pstnCoordinator::refreshBridgeStatus,
        onEnableBluetoothPairing = { viewModel.pstnCoordinator.enableBluetoothPairing(60) },
        onSelectPersona = viewModel.pstnCoordinator::selectPersona,
        onSavePersona = viewModel.pstnCoordinator::savePersona,
        onDeletePersona = viewModel.pstnCoordinator::deletePersona,
        onSaveTemplate = { title, objective, opening, extra, personaId ->
            viewModel.pstnCoordinator.saveTemplate(
                title = title,
                objectiveTemplate = objective,
                openingLineTemplate = opening,
                extraContext = extra,
                personaId = personaId,
            )
        },
        onDeleteTemplate = viewModel.pstnCoordinator::deleteTemplate,
        onSaveContactNote = { displayName, phone, nickname, relationship, profileBackground, communicationTips, notes, preferredPersonaId ->
            viewModel.pstnCoordinator.saveContactNote(
                displayName = displayName,
                phoneNumber = phone,
                relationship = relationship,
                notes = notes,
                preferredPersonaId = preferredPersonaId,
                nickname = nickname,
                profileBackground = profileBackground,
                communicationTips = communicationTips,
            )
        },
        onUpdateDraft = viewModel.pstnCoordinator::updateSetupDraft,
        onClearDraft = viewModel.pstnCoordinator::clearSetupDraft,
        onClearFeedback = viewModel.pstnCoordinator::clearFeedbackMessages,
        onClearError = viewModel.pstnCoordinator::clearError,
        onPrepareCall = viewModel.pstnCoordinator::prepareCall,
        onConfirmStartCall = viewModel.pstnCoordinator::confirmAndStartCall,
        onClearProposal = viewModel.pstnCoordinator::clearProposal,
        onDismiss = {
            val shouldNotifyDraft = pstnState.setupDraft.hasContent || pstnState.pendingProposal != null
            viewModel.pstnCoordinator.closeSetupSheet(clearDraft = false)
            if (shouldNotifyDraft) {
                appFeedback?.showInfo(
                    message = "已暂存代打草稿，下次打开可继续填写",
                    actionLabel = "继续填写",
                    onAction = { viewModel.pstnCoordinator.openSetupSheet() },
                )
            }
        },
    )
}

@Composable
internal fun PstnMonitorOverlayRoute(
    viewModel: AppShellViewModel,
    prefs: AppPreferences,
) {
    val pstnState by viewModel.pstnCoordinator.state.collectAsState()
    val sessionState by viewModel.sessionCoordinator.state.collectAsState()
    val activeVoiceLabel = rememberActiveVoiceLabel(prefs, sessionState.voiceConfig)

    PstnCallMonitorOverlay(
        uiState = pstnState,
        voiceLabel = activeVoiceLabel,
        onToggleTakeover = viewModel.pstnCoordinator::toggleHumanTakeover,
        onToggleMonitorAudio = viewModel.pstnCoordinator::toggleMonitorAudio,
        onToggleRemoteControlMode = viewModel.pstnCoordinator::toggleRemoteControlMode,
        onSendDtmf = viewModel.pstnCoordinator::sendDtmfDigit,
        onSendWhisper = viewModel.pstnCoordinator::sendWhisperHint,
        onTranscribeWhisper = viewModel.pstnCoordinator::transcribeWhisperPcm16k,
        onHangUp = viewModel.pstnCoordinator::hangUpCall,
        onDismissEnded = viewModel.pstnCoordinator::dismissEndedOverlay,
        onClearError = viewModel.pstnCoordinator::clearError,
    )
}
