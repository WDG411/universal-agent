package com.agentreact.android.ui.voice

import android.Manifest
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Bluetooth
import androidx.compose.material.icons.rounded.BluetoothConnected
import androidx.compose.material.icons.rounded.Call
import androidx.compose.material.icons.rounded.CheckCircle
import androidx.compose.material.icons.rounded.Contacts
import androidx.compose.material.icons.rounded.Edit
import androidx.compose.material.icons.rounded.PhoneForwarded
import androidx.compose.material.icons.rounded.Refresh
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
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentreact.android.core.contacts.DeviceContactItem
import com.agentreact.android.core.contacts.DeviceContactsRepository
import com.agentreact.android.ui.theme.FlInnerShape
import com.agentreact.android.ui.theme.FlPillShape
import com.agentreact.android.ui.theme.FlTonalCard
import com.agentreact.android.ui.theme.LocalSemanticColors
import com.agentreact.android.voice.PstnMonitorUiState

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
        relationship: String,
        notes: String,
        preferredPersonaId: String?,
    ) -> Unit,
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
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    val semantics = LocalSemanticColors.current

    var phoneNumber by remember(uiState.prefillPhoneNumber) {
        mutableStateOf(uiState.prefillPhoneNumber)
    }
    var contactName by remember(uiState.prefillContactName) {
        mutableStateOf(uiState.prefillContactName)
    }
    var objective by remember(uiState.prefillObjective) {
        mutableStateOf(uiState.prefillObjective)
    }
    var extraContext by remember { mutableStateOf("") }
    var customOpeningLine by remember { mutableStateOf("") }
    var editedProposalObjective by remember(uiState.pendingProposal?.proposalId) {
        mutableStateOf(uiState.pendingProposal?.objective.orEmpty())
    }
    var editedProposalOpeningLine by remember(uiState.pendingProposal?.proposalId) {
        mutableStateOf(uiState.pendingProposal?.openingLine.orEmpty())
    }
    var editedProposalExtraContext by remember(uiState.pendingProposal?.proposalId) {
        mutableStateOf(uiState.pendingProposal?.extraContext.orEmpty())
    }

    var contactsGranted by remember { mutableStateOf(contactsRepository.hasContactsPermission()) }
    var showContactsList by remember { mutableStateOf(false) }
    var contactSearchQuery by remember { mutableStateOf("") }
    var contactsList by remember { mutableStateOf<List<DeviceContactItem>>(emptyList()) }

    val contactsPermissionLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.RequestPermission(),
    ) { granted ->
        contactsGranted = granted
        if (granted) {
            showContactsList = true
        }
    }

    LaunchedEffect(contactsGranted, showContactsList, contactSearchQuery) {
        if (contactsGranted && showContactsList) {
            contactsList = contactsRepository.searchContacts(contactSearchQuery, limit = 30)
        }
    }

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        containerColor = semantics.cardSurface,
        shape = RoundedCornerShape(topStart = 28.dp, topEnd = 28.dp),
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 20.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            // 标题栏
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
                        text = "当前音色：$voiceLabel · 支持实时耳语提词与真身接管",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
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
                statusMessage = uiState.personaStatusMessage,
                onSelectPersona = onSelectPersona,
                onSave = onSavePersona,
                onDelete = onDeletePersona,
            )

            if (!uiState.assetStatusMessage.isNullOrBlank()) {
                Text(
                    text = uiState.assetStatusMessage,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.primary,
                )
            }

            if (!uiState.error.isNullOrBlank()) {
                Surface(
                    shape = FlInnerShape,
                    color = MaterialTheme.colorScheme.errorContainer,
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Text(
                        text = uiState.error,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onErrorContainer,
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                    )
                }
            }

            val proposal = uiState.pendingProposal
            if (proposal != null) {
                // 2B. HITL 外呼确认单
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
                            value = editedProposalObjective,
                            onValueChange = { editedProposalObjective = it },
                            label = { Text("本次代打沟通目标（可微调）") },
                            minLines = 2,
                            maxLines = 4,
                            shape = FlInnerShape,
                            modifier = Modifier.fillMaxWidth(),
                        )
                        val openingSourceLabel = when (proposal.openingLineSource) {
                            "llm" -> "首句开场白（AI 已润色，可修改）"
                            "user" -> "首句开场白（手动输入，可修改）"
                            else -> "首句开场白（默认模板，可修改）"
                        }
                        OutlinedTextField(
                            value = editedProposalOpeningLine,
                            onValueChange = { editedProposalOpeningLine = it },
                            label = { Text(openingSourceLabel) },
                            minLines = 2,
                            maxLines = 4,
                            shape = FlInnerShape,
                            modifier = Modifier.fillMaxWidth(),
                        )
                        OutlinedTextField(
                            value = editedProposalExtraContext,
                            onValueChange = { editedProposalExtraContext = it },
                            label = { Text("临场补充说明（可选，可微调）") },
                            placeholder = { Text("例如备选时间、底线条件等") },
                            minLines = 1,
                            maxLines = 3,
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
                                        editedProposalObjective,
                                        editedProposalOpeningLine,
                                        editedProposalExtraContext,
                                    )
                                },
                                enabled = !uiState.isStartingCall && editedProposalObjective.isNotBlank(),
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
                // 2A. 快捷场景模板 + 最近通话重拨
                PstnQuickTemplatesSection(
                    savedTemplates = uiState.templates,
                    currentObjective = objective,
                    currentOpeningLine = customOpeningLine,
                    currentExtraContext = extraContext,
                    selectedPersonaId = uiState.selectedPersonaId,
                    isSaving = uiState.isSavingAsset,
                    onApplyTemplate = { obj, opening, extra, tplPersonaId ->
                        objective = obj
                        if (opening.isNotBlank()) customOpeningLine = opening
                        if (extra.isNotBlank()) extraContext = extra
                        if (!tplPersonaId.isNullOrBlank()) onSelectPersona(tplPersonaId)
                    },
                    onSaveTemplate = onSaveTemplate,
                    onDeleteTemplate = onDeleteTemplate,
                )

                PstnRecentCallsSection(
                    recentCalls = uiState.recentCalls,
                    onSelectForRedial = { call ->
                        phoneNumber = call.phoneNumber
                        contactName = call.contactName
                        if (call.objective.isNotBlank()) objective = call.objective
                    },
                )

                // 2B. 填写号码、通讯录选号与任务目标
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    OutlinedTextField(
                        value = phoneNumber,
                        onValueChange = { phoneNumber = it },
                        label = { Text("对方电话号码") },
                        placeholder = { Text("例如 13800138000") },
                        singleLine = true,
                        shape = FlInnerShape,
                        modifier = Modifier.weight(1f),
                    )
                    FilledTonalButton(
                        onClick = {
                            if (contactsGranted) {
                                showContactsList = !showContactsList
                            } else {
                                contactsPermissionLauncher.launch(Manifest.permission.READ_CONTACTS)
                            }
                        },
                        shape = FlInnerShape,
                        contentPadding = PaddingValues(horizontal = 12.dp, vertical = 14.dp),
                    ) {
                        Icon(Icons.Rounded.Contacts, contentDescription = null, modifier = Modifier.size(18.dp))
                        Spacer(modifier = Modifier.width(4.dp))
                        Text("通讯录")
                    }
                }

                if (showContactsList && contactsGranted) {
                    FlTonalCard(modifier = Modifier.fillMaxWidth()) {
                        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                            OutlinedTextField(
                                value = contactSearchQuery,
                                onValueChange = { contactSearchQuery = it },
                                placeholder = { Text("搜索联系人姓名或号码…") },
                                singleLine = true,
                                shape = FlInnerShape,
                                modifier = Modifier.fillMaxWidth(),
                            )
                            if (contactsList.isEmpty()) {
                                Text(
                                    text = "未找到匹配的通讯录联系人",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            } else {
                                LazyColumn(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .heightIn(max = 160.dp),
                                    verticalArrangement = Arrangement.spacedBy(4.dp),
                                ) {
                                    items(contactsList, key = { "${it.id}_${it.phoneNumber}" }) { item ->
                                        Surface(
                                            shape = FlInnerShape,
                                            color = MaterialTheme.colorScheme.surfaceContainerLow,
                                            modifier = Modifier
                                                .fillMaxWidth()
                                                .clip(FlInnerShape)
                                                .clickable {
                                                    contactName = item.displayName
                                                    phoneNumber = item.phoneNumber
                                                    showContactsList = false
                                                },
                                        ) {
                                            Row(
                                                modifier = Modifier
                                                    .fillMaxWidth()
                                                    .padding(horizontal = 12.dp, vertical = 8.dp),
                                                verticalAlignment = Alignment.CenterVertically,
                                            ) {
                                                Text(
                                                    text = item.displayName,
                                                    style = MaterialTheme.typography.bodyMedium,
                                                    fontWeight = FontWeight.SemiBold,
                                                    modifier = Modifier.weight(1f),
                                                )
                                                Text(
                                                    text = item.phoneNumber,
                                                    style = MaterialTheme.typography.bodySmall,
                                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                                )
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                PstnContactNoteCard(
                    phoneNumber = phoneNumber,
                    contactName = contactName,
                    contacts = uiState.contacts,
                    selectedPersonaId = uiState.selectedPersonaId,
                    isSaving = uiState.isSavingAsset,
                    onSaveContact = onSaveContactNote,
                )

                OutlinedTextField(
                    value = contactName,
                    onValueChange = { contactName = it },
                    label = { Text("对方称呼（可选）") },
                    placeholder = { Text("例如 张师傅 / 顺丰快递") },
                    singleLine = true,
                    shape = FlInnerShape,
                    modifier = Modifier.fillMaxWidth(),
                )

                OutlinedTextField(
                    value = objective,
                    onValueChange = { objective = it },
                    label = { Text("代打沟通事项（必填）") },
                    placeholder = { Text("例如：告诉快递员把包裹放门口鞋柜上，到了发个短信就行") },
                    minLines = 2,
                    maxLines = 4,
                    shape = FlInnerShape,
                    modifier = Modifier.fillMaxWidth(),
                )

                OutlinedTextField(
                    value = extraContext,
                    onValueChange = { extraContext = it },
                    label = { Text("临场补充说明（可选）") },
                    placeholder = { Text("例如：备选时间、特殊要求或注意事项") },
                    minLines = 1,
                    maxLines = 3,
                    shape = FlInnerShape,
                    modifier = Modifier.fillMaxWidth(),
                )

                OutlinedTextField(
                    value = customOpeningLine,
                    onValueChange = { customOpeningLine = it },
                    label = { Text("自定义首句开场白（留空由 AI 按本人语气生成）") },
                    singleLine = true,
                    shape = FlInnerShape,
                    modifier = Modifier.fillMaxWidth(),
                )

                Button(
                    onClick = {
                        onPrepareCall(
                            phoneNumber,
                            contactName,
                            objective,
                            extraContext,
                            customOpeningLine,
                            activeThreadId,
                            uiState.selectedPersonaId,
                        )
                    },
                    enabled = !uiState.isPreparing && phoneNumber.isNotBlank() && objective.isNotBlank(),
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
    }
}

@Composable
private fun PstnGatewayStatusCard(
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
