package com.agentreact.android.ui.voice

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Call
import androidx.compose.material.icons.rounded.CheckCircle
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Contacts
import androidx.compose.material.icons.rounded.Edit
import androidx.compose.material.icons.rounded.PhoneForwarded
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SheetValue
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentreact.android.core.contacts.DeviceContactsRepository
import com.agentreact.android.ui.theme.AppMessageHost
import com.agentreact.android.ui.theme.FlInnerShape
import com.agentreact.android.ui.theme.FlPillShape
import com.agentreact.android.ui.theme.FlTonalCard
import com.agentreact.android.ui.theme.LocalAppFeedback
import com.agentreact.android.ui.theme.LocalSemanticColors
import com.agentreact.android.ui.theme.rememberAppFeedbackController
import com.agentreact.android.voice.PstnMonitorUiState
import com.agentreact.android.voice.PstnSetupDraft

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun PstnCallSetupSheet(
    uiState: PstnMonitorUiState,
    contactsRepository: DeviceContactsRepository,
    voiceLabel: String,
    activeThreadId: String?,
    onRefreshStatus: () -> Unit,
    onEnableBluetoothPairing: () -> Unit,
    onSelectPersona: (String?) -> Unit,
    onSavePersona: (
        id: String?,
        name: String,
        selfName: String,
        speakingStyle: String,
        background: String,
        isDefault: Boolean,
    ) -> Unit,
    onDeletePersona: (String) -> Unit,
    onSaveTemplate: (
        title: String,
        objectiveTemplate: String,
        openingLineTemplate: String,
        extraContext: String,
        personaId: String?,
    ) -> Unit,
    onDeleteTemplate: (String) -> Unit,
    onSaveContactNote: (
        displayName: String,
        phoneNumber: String,
        nickname: String,
        relationship: String,
        profileBackground: String,
        communicationTips: String,
        notes: String,
        preferredPersonaId: String?,
    ) -> Unit,
    onUpdateDraft: ((PstnSetupDraft) -> PstnSetupDraft) -> Unit,
    onClearDraft: () -> Unit,
    onClearFeedback: () -> Unit,
    onClearError: () -> Unit,
    onPrepareCall: (
        phoneNumber: String,
        contactName: String,
        objective: String,
        extraContext: String?,
        openingLine: String?,
        threadId: String?,
        personaId: String?,
    ) -> Unit,
    onConfirmStartCall: (
        objectiveOverride: String?,
        openingLineOverride: String?,
        extraContextOverride: String?,
    ) -> Unit,
    onClearProposal: () -> Unit,
    onDismiss: () -> Unit,
) {
    val isBusyTransition = uiState.isPreparing || uiState.isStartingCall
    val sheetState = rememberModalBottomSheetState(
        skipPartiallyExpanded = true,
        confirmValueChange = { target ->
            target != SheetValue.Hidden || !isBusyTransition
        },
    )
    val semantics = LocalSemanticColors.current
    val fallbackFeedback = rememberAppFeedbackController()
    val sheetFeedback = LocalAppFeedback.current ?: fallbackFeedback

    val draft = uiState.setupDraft
    val hasDraftOrProposal = draft.hasContent || uiState.pendingProposal != null
    var showContactsPicker by remember { mutableStateOf(false) }

    val sheetNotice = uiState.personaStatusMessage ?: uiState.assetStatusMessage
    LaunchedEffect(sheetNotice) {
        val msg = sheetNotice?.trim()
        if (!msg.isNullOrEmpty()) {
            sheetFeedback.showSuccess(msg)
            onClearFeedback()
        }
    }
    LaunchedEffect(uiState.error) {
        val err = uiState.error?.trim()
        if (!err.isNullOrEmpty()) {
            sheetFeedback.showError(err)
            onClearError()
        }
    }

    ModalBottomSheet(
        onDismissRequest = {
            if (!isBusyTransition) {
                onDismiss()
            }
        },
        sheetState = sheetState,
        containerColor = semantics.cardSurface,
        shape = RoundedCornerShape(topStart = 28.dp, topEnd = 28.dp),
    ) {
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .imePadding(),
        ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .verticalScroll(rememberScrollState())
                    .padding(horizontal = 20.dp, vertical = 8.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                // 标题栏（提供一键清空草稿与明确关闭按钮；下滑/点击外部遮罩自动暂存草稿）
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Surface(
                        shape = CircleShape,
                        color = MaterialTheme.colorScheme.primaryContainer,
                        modifier = Modifier.size(40.dp),
                    ) {
                        Box(contentAlignment = Alignment.Center) {
                            Icon(
                                imageVector = Icons.Rounded.PhoneForwarded,
                                contentDescription = null,
                                tint = MaterialTheme.colorScheme.onPrimaryContainer,
                                modifier = Modifier.size(20.dp),
                            )
                        }
                    }
                    Spacer(modifier = Modifier.width(12.dp))
                    Column(modifier = Modifier.weight(1f)) {
                        Text(
                            text = "AI 克隆音色代打电话",
                            style = MaterialTheme.typography.titleMedium,
                            fontWeight = FontWeight.Bold,
                        )
                        Text(
                            text = "当前音色：$voiceLabel · 内容自动暂存草稿",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                    if (hasDraftOrProposal && !isBusyTransition) {
                        TextButton(
                            onClick = {
                                onClearDraft()
                                sheetFeedback.showInfo("已清空当前填写内容")
                            },
                            contentPadding = PaddingValues(horizontal = 8.dp, vertical = 4.dp),
                        ) {
                            Text("清空", style = MaterialTheme.typography.labelMedium)
                        }
                    }
                    IconButton(
                        onClick = {
                            if (!isBusyTransition) onDismiss()
                        },
                        enabled = !isBusyTransition,
                        modifier = Modifier.size(32.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Close,
                            contentDescription = "暂存并收起",
                            modifier = Modifier.size(18.dp),
                        )
                    }
                }

                // 1. G15 蓝牙 / 电话通道状态卡片
                PstnGatewayStatusCard(
                    uiState = uiState,
                    onRefreshStatus = onRefreshStatus,
                    onEnableBluetoothPairing = onEnableBluetoothPairing,
                )

                // 1B. 本人多套分身档案（折叠卡）
                PstnPersonaEditorCard(
                    persona = uiState.persona,
                    personas = uiState.personas,
                    selectedPersonaId = uiState.selectedPersonaId,
                    isLoading = uiState.isLoadingPersona,
                    isSaving = uiState.isSavingPersona,
                    statusMessage = null,
                    onSelectPersona = onSelectPersona,
                    onSave = onSavePersona,
                    onDelete = onDeletePersona,
                )

                val proposal = uiState.pendingProposal
                if (proposal != null) {
                    // 2A. HITL 外呼确认单（微调内容同步持久化到草稿）
                    FlTonalCard(modifier = Modifier.fillMaxWidth()) {
                        Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                            Row(verticalAlignment = Alignment.CenterVertically) {
                                Icon(
                                    imageVector = Icons.Rounded.CheckCircle,
                                    contentDescription = null,
                                    tint = MaterialTheme.colorScheme.primary,
                                    modifier = Modifier.size(18.dp),
                                )
                                Spacer(modifier = Modifier.width(6.dp))
                                Text(
                                    text = "外呼人工确认单（HITL 安全门控）",
                                    style = MaterialTheme.typography.titleSmall,
                                    fontWeight = FontWeight.Bold,
                                )
                            }
                            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f))
                            Text(
                                text = if (proposal.contactName.isBlank()) {
                                    "呼叫号码：${proposal.phoneNumber}"
                                } else {
                                    "呼叫对象：${proposal.contactName}（${proposal.phoneNumber}）"
                                },
                                style = MaterialTheme.typography.bodyMedium,
                                fontWeight = FontWeight.SemiBold,
                            )
                            OutlinedTextField(
                                value = draft.proposalObjective,
                                onValueChange = { v -> onUpdateDraft { it.copy(proposalObjective = v) } },
                                label = { Text("本次代打沟通目标（可微调）") },
                                minLines = 2,
                                maxLines = 4,
                                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Text),
                                shape = FlInnerShape,
                                modifier = Modifier.fillMaxWidth(),
                            )
                            val openingSourceLabel = when (proposal.openingLineSource) {
                                "llm" -> "首句开场白（AI 已润色，可修改）"
                                "user" -> "首句开场白（手动输入，可修改）"
                                else -> "首句开场白（默认模板，可修改）"
                            }
                            OutlinedTextField(
                                value = draft.proposalOpeningLine,
                                onValueChange = { v -> onUpdateDraft { it.copy(proposalOpeningLine = v) } },
                                label = { Text(openingSourceLabel) },
                                minLines = 2,
                                maxLines = 4,
                                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Text),
                                shape = FlInnerShape,
                                modifier = Modifier.fillMaxWidth(),
                            )
                            OutlinedTextField(
                                value = draft.proposalExtraContext,
                                onValueChange = { v -> onUpdateDraft { it.copy(proposalExtraContext = v) } },
                                label = { Text("临场补充说明（可选，可微调）") },
                                placeholder = { Text("例如备选时间、底线条件等") },
                                minLines = 1,
                                maxLines = 3,
                                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Text),
                                shape = FlInnerShape,
                                modifier = Modifier.fillMaxWidth(),
                            )
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.spacedBy(10.dp),
                            ) {
                                OutlinedButton(
                                    onClick = onClearProposal,
                                    enabled = !uiState.isStartingCall,
                                    shape = FlPillShape,
                                    modifier = Modifier.weight(1f),
                                ) {
                                    Icon(Icons.Rounded.Edit, contentDescription = null, modifier = Modifier.size(16.dp))
                                    Spacer(modifier = Modifier.width(6.dp))
                                    Text("返回修改")
                                }
                                Button(
                                    onClick = {
                                        onConfirmStartCall(
                                            draft.proposalObjective,
                                            draft.proposalOpeningLine,
                                            draft.proposalExtraContext,
                                        )
                                    },
                                    enabled = !uiState.isStartingCall && draft.proposalObjective.isNotBlank(),
                                    shape = FlPillShape,
                                    modifier = Modifier.weight(1.4f),
                                ) {
                                    if (uiState.isStartingCall) {
                                        CircularProgressIndicator(
                                            modifier = Modifier.size(16.dp),
                                            strokeWidth = 2.dp,
                                            color = MaterialTheme.colorScheme.onPrimary,
                                        )
                                    } else {
                                        Icon(Icons.Rounded.Call, contentDescription = null, modifier = Modifier.size(16.dp))
                                    }
                                    Spacer(modifier = Modifier.width(6.dp))
                                    Text(if (uiState.isStartingCall) "正在呼叫…" else "确认让 AI 拨打")
                                }
                            }
                        }
                    }
                } else {
                    // 2B. 快捷场景模板 + 最近通话重拨
                    PstnQuickTemplatesSection(
                        savedTemplates = uiState.templates,
                        currentObjective = draft.objective,
                        currentOpeningLine = draft.customOpeningLine,
                        currentExtraContext = draft.extraContext,
                        selectedPersonaId = uiState.selectedPersonaId,
                        isSaving = uiState.isSavingAsset,
                        onApplyTemplate = { obj, opening, extra, tplPersonaId ->
                            onUpdateDraft { cur ->
                                cur.copy(
                                    objective = obj,
                                    customOpeningLine = if (opening.isNotBlank()) opening else cur.customOpeningLine,
                                    extraContext = if (extra.isNotBlank()) extra else cur.extraContext,
                                )
                            }
                            if (!tplPersonaId.isNullOrBlank()) onSelectPersona(tplPersonaId)
                        },
                        onSaveTemplate = onSaveTemplate,
                        onDeleteTemplate = onDeleteTemplate,
                    )

                    PstnRecentCallsSection(
                        recentCalls = uiState.recentCalls,
                        onSelectForRedial = { call ->
                            onUpdateDraft { cur ->
                                cur.copy(
                                    phoneNumber = call.phoneNumber,
                                    contactName = call.contactName,
                                    objective = if (call.objective.isNotBlank()) call.objective else cur.objective,
                                )
                            }
                        },
                    )

                    // 2C. 填写号码 + 统一通讯录选号（软件常用通讯录优先 + 手机系统通讯录）
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        OutlinedTextField(
                            value = draft.phoneNumber,
                            onValueChange = { v -> onUpdateDraft { it.copy(phoneNumber = v) } },
                            label = { Text("对方电话号码") },
                            placeholder = { Text("例如 13800138000") },
                            singleLine = true,
                            keyboardOptions = KeyboardOptions(
                                keyboardType = KeyboardType.Phone,
                                imeAction = ImeAction.Next,
                            ),
                            shape = FlInnerShape,
                            modifier = Modifier.weight(1f),
                        )
                        FilledTonalButton(
                            onClick = { showContactsPicker = !showContactsPicker },
                            shape = FlInnerShape,
                            contentPadding = PaddingValues(horizontal = 12.dp, vertical = 14.dp),
                        ) {
                            Icon(Icons.Rounded.Contacts, contentDescription = null, modifier = Modifier.size(18.dp))
                            Spacer(modifier = Modifier.width(4.dp))
                            Text(
                                if (uiState.contacts.isNotEmpty()) {
                                    "通讯录 (${uiState.contacts.size})"
                                } else {
                                    "通讯录"
                                },
                            )
                        }
                    }

                    if (showContactsPicker) {
                        PstnContactsPickerCard(
                            savedContacts = uiState.contacts,
                            personas = uiState.personas,
                            contactsRepository = contactsRepository,
                            onSelectSavedContact = { contact ->
                                onUpdateDraft {
                                    it.copy(
                                        contactName = contact.displayName,
                                        phoneNumber = contact.phoneNumber,
                                    )
                                }
                                val preferredId = contact.preferredPersonaId?.takeIf { id -> id.isNotBlank() }
                                if (preferredId != null) {
                                    onSelectPersona(preferredId)
                                }
                                showContactsPicker = false
                            },
                            onSelectDeviceContact = { item ->
                                onUpdateDraft {
                                    it.copy(
                                        contactName = item.displayName,
                                        phoneNumber = item.phoneNumber,
                                    )
                                }
                                showContactsPicker = false
                            },
                            onClose = { showContactsPicker = false },
                        )
                    }

                    PstnContactNoteCard(
                        phoneNumber = draft.phoneNumber,
                        contactName = draft.contactName,
                        contacts = uiState.contacts,
                        selectedPersonaId = uiState.selectedPersonaId,
                        isSaving = uiState.isSavingAsset,
                        onSaveContact = onSaveContactNote,
                    )

                    OutlinedTextField(
                        value = draft.contactName,
                        onValueChange = { v -> onUpdateDraft { it.copy(contactName = v) } },
                        label = { Text("对方称呼（可选）") },
                        placeholder = { Text("例如 张师傅 / 顺丰快递") },
                        singleLine = true,
                        keyboardOptions = KeyboardOptions(
                            keyboardType = KeyboardType.Text,
                            imeAction = ImeAction.Next,
                        ),
                        shape = FlInnerShape,
                        modifier = Modifier.fillMaxWidth(),
                    )

                    OutlinedTextField(
                        value = draft.objective,
                        onValueChange = { v -> onUpdateDraft { it.copy(objective = v) } },
                        label = { Text("代打沟通事项（必填）") },
                        placeholder = { Text("例如：告诉快递员把包裹放门口鞋柜上，到了发个短信就行") },
                        minLines = 2,
                        maxLines = 4,
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Text),
                        shape = FlInnerShape,
                        modifier = Modifier.fillMaxWidth(),
                    )

                    OutlinedTextField(
                        value = draft.extraContext,
                        onValueChange = { v -> onUpdateDraft { it.copy(extraContext = v) } },
                        label = { Text("临场补充说明（可选）") },
                        placeholder = { Text("例如：备选时间、特殊要求或注意事项") },
                        minLines = 1,
                        maxLines = 3,
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Text),
                        shape = FlInnerShape,
                        modifier = Modifier.fillMaxWidth(),
                    )

                    OutlinedTextField(
                        value = draft.customOpeningLine,
                        onValueChange = { v -> onUpdateDraft { it.copy(customOpeningLine = v) } },
                        label = { Text("自定义首句开场白（留空由 AI 按本人语气生成）") },
                        singleLine = true,
                        keyboardOptions = KeyboardOptions(
                            keyboardType = KeyboardType.Text,
                            imeAction = ImeAction.Done,
                        ),
                        shape = FlInnerShape,
                        modifier = Modifier.fillMaxWidth(),
                    )

                    Button(
                        onClick = {
                            onPrepareCall(
                                draft.phoneNumber,
                                draft.contactName,
                                draft.objective,
                                draft.extraContext,
                                draft.customOpeningLine,
                                activeThreadId,
                                uiState.selectedPersonaId,
                            )
                        },
                        enabled = !uiState.isPreparing && draft.phoneNumber.isNotBlank() && draft.objective.isNotBlank(),
                        shape = FlPillShape,
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(48.dp),
                    ) {
                        if (uiState.isPreparing) {
                            CircularProgressIndicator(
                                modifier = Modifier.size(18.dp),
                                strokeWidth = 2.dp,
                                color = MaterialTheme.colorScheme.onPrimary,
                            )
                            Spacer(modifier = Modifier.width(8.dp))
                        }
                        Text("生成外呼确认单", style = MaterialTheme.typography.labelLarge)
                    }
                }

                Spacer(modifier = Modifier.height(10.dp))
            }

            AppMessageHost(
                controller = sheetFeedback,
                applySystemBarPadding = false,
                modifier = Modifier.align(Alignment.TopCenter),
            )
        }
    }
}
