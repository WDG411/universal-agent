package com.agentreact.android.ui.settings

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.BookmarkBorder
import androidx.compose.material.icons.rounded.ContactPhone
import androidx.compose.material.icons.rounded.DeleteOutline
import androidx.compose.material.icons.rounded.Edit
import androidx.compose.material.icons.rounded.Person
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentreact.android.core.contacts.DeviceContactsRepository
import com.agentreact.android.core.network.PstnCallTemplate
import com.agentreact.android.core.network.PstnContact
import com.agentreact.android.core.network.PstnPersona
import com.agentreact.android.ui.theme.FeedbackBanners
import com.agentreact.android.ui.theme.FlConfirmDialog
import com.agentreact.android.ui.theme.FlEmptyState
import com.agentreact.android.ui.theme.FlPillShape
import com.agentreact.android.ui.theme.FlSectionHeader
import com.agentreact.android.ui.theme.FlTagPill
import com.agentreact.android.ui.theme.FlTonalCard
import com.agentreact.android.ui.theme.SegmentedPillTabs
import com.agentreact.android.voice.PstnCallCoordinator

private enum class SettingsPstnTab(val label: String) {
    PERSONAS("分身档案"),
    CONTACTS("常用通讯录"),
    TEMPLATES("场景模板"),
}

private sealed interface SettingsPstnDialogState {
    data object None : SettingsPstnDialogState
    data class EditPersona(val persona: PstnPersona?) : SettingsPstnDialogState
    data class DeletePersona(val persona: PstnPersona) : SettingsPstnDialogState
    data class EditContact(val contact: PstnContact?) : SettingsPstnDialogState
    data class DeleteContact(val contact: PstnContact) : SettingsPstnDialogState
    data class EditTemplate(val template: PstnCallTemplate?) : SettingsPstnDialogState
    data class DeleteTemplate(val template: PstnCallTemplate) : SettingsPstnDialogState
}

@Composable
internal fun SettingsPstnSubPage(
    pstnCoordinator: PstnCallCoordinator,
    contactsRepository: DeviceContactsRepository,
) {
    val uiState by pstnCoordinator.state.collectAsState()
    var activeTab by remember { mutableStateOf(SettingsPstnTab.PERSONAS) }
    var dialog by remember { mutableStateOf<SettingsPstnDialogState>(SettingsPstnDialogState.None) }

    val personaMap = remember(uiState.personas) {
        uiState.personas.mapNotNull { p -> p.id?.let { it to p } }.toMap()
    }
    val busy = uiState.isSavingPersona || uiState.isSavingAsset
    val notice = uiState.personaStatusMessage ?: uiState.assetStatusMessage

    Column(
        modifier = Modifier
            .fillMaxSize()
            .padding(horizontal = 16.dp),
    ) {
        SegmentedPillTabs(
            items = SettingsPstnTab.entries,
            selectedItem = activeTab,
            labelProvider = { it.label },
            onSelect = { activeTab = it },
            modifier = Modifier.padding(vertical = 8.dp),
        )

        FeedbackBanners(
            notice = notice,
            error = uiState.error,
            onDismissNotice = pstnCoordinator::clearFeedbackMessages,
            onDismissError = pstnCoordinator::clearError,
        )

        if (uiState.isLoadingPersona && uiState.personas.isEmpty() && uiState.contacts.isEmpty() && uiState.templates.isEmpty()) {
            Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                CircularProgressIndicator()
            }
        } else {
            when (activeTab) {
                SettingsPstnTab.PERSONAS -> PstnPersonasManageTab(
                    personas = uiState.personas,
                    busy = busy,
                    onCreate = { dialog = SettingsPstnDialogState.EditPersona(null) },
                    onEdit = { dialog = SettingsPstnDialogState.EditPersona(it) },
                    onDelete = { dialog = SettingsPstnDialogState.DeletePersona(it) },
                )

                SettingsPstnTab.CONTACTS -> PstnContactsManageTab(
                    contacts = uiState.contacts,
                    personaMap = personaMap,
                    busy = busy,
                    onCreate = { dialog = SettingsPstnDialogState.EditContact(null) },
                    onEdit = { dialog = SettingsPstnDialogState.EditContact(it) },
                    onDelete = { dialog = SettingsPstnDialogState.DeleteContact(it) },
                )

                SettingsPstnTab.TEMPLATES -> PstnTemplatesManageTab(
                    templates = uiState.templates,
                    personaMap = personaMap,
                    busy = busy,
                    onCreate = { dialog = SettingsPstnDialogState.EditTemplate(null) },
                    onEdit = { dialog = SettingsPstnDialogState.EditTemplate(it) },
                    onDelete = { dialog = SettingsPstnDialogState.DeleteTemplate(it) },
                )
            }
        }
    }

    when (val activeDialog = dialog) {
        SettingsPstnDialogState.None -> Unit

        is SettingsPstnDialogState.EditPersona -> PstnPersonaEditDialog(
            editing = activeDialog.persona,
            defaultWhenEmpty = uiState.personas.isEmpty(),
            busy = busy,
            onDismiss = { dialog = SettingsPstnDialogState.None },
            onSave = { id, name, selfName, style, bg, isDefault ->
                pstnCoordinator.savePersona(id, name, selfName, style, bg, isDefault)
                dialog = SettingsPstnDialogState.None
            },
        )

        is SettingsPstnDialogState.DeletePersona -> FlConfirmDialog(
            title = "删除分身档案",
            message = "确认删除分身「${activeDialog.persona.name.ifBlank { "未命名分身" }}」？已绑定的联系人或模板将自动回退到默认分身。",
            confirmLabel = "删除",
            destructive = true,
            onDismiss = { dialog = SettingsPstnDialogState.None },
            onConfirm = {
                activeDialog.persona.id?.let(pstnCoordinator::deletePersona)
                dialog = SettingsPstnDialogState.None
            },
        )

        is SettingsPstnDialogState.EditContact -> PstnContactEditDialog(
            editing = activeDialog.contact,
            personas = uiState.personas,
            contactsRepository = contactsRepository,
            busy = busy,
            onDismiss = { dialog = SettingsPstnDialogState.None },
            onSave = { id, displayName, phone, nickname, relationship, profileBackground, communicationTips, notes, preferredPersonaId ->
                pstnCoordinator.saveContactNote(
                    displayName = displayName,
                    phoneNumber = phone,
                    relationship = relationship,
                    notes = notes,
                    preferredPersonaId = preferredPersonaId,
                    id = id,
                    nickname = nickname,
                    profileBackground = profileBackground,
                    communicationTips = communicationTips,
                )
                dialog = SettingsPstnDialogState.None
            },
        )

        is SettingsPstnDialogState.DeleteContact -> FlConfirmDialog(
            title = "删除常用联系人",
            message = "确认删除「${activeDialog.contact.displayName}（${activeDialog.contact.phoneNumber}）」的专属备注记录？此操作不会修改手机系统通讯录。",
            confirmLabel = "删除",
            destructive = true,
            onDismiss = { dialog = SettingsPstnDialogState.None },
            onConfirm = {
                pstnCoordinator.deleteContact(activeDialog.contact.id)
                dialog = SettingsPstnDialogState.None
            },
        )

        is SettingsPstnDialogState.EditTemplate -> PstnTemplateEditDialog(
            editing = activeDialog.template,
            personas = uiState.personas,
            busy = busy,
            onDismiss = { dialog = SettingsPstnDialogState.None },
            onSave = { id, title, objective, openingLine, extraContext, personaId ->
                pstnCoordinator.saveTemplate(
                    title = title,
                    objectiveTemplate = objective,
                    openingLineTemplate = openingLine,
                    extraContext = extraContext,
                    personaId = personaId,
                    id = id,
                )
                dialog = SettingsPstnDialogState.None
            },
        )

        is SettingsPstnDialogState.DeleteTemplate -> FlConfirmDialog(
            title = "删除场景模板",
            message = "确认删除场景模板「${activeDialog.template.title}」？",
            confirmLabel = "删除",
            destructive = true,
            onDismiss = { dialog = SettingsPstnDialogState.None },
            onConfirm = {
                pstnCoordinator.deleteTemplate(activeDialog.template.id)
                dialog = SettingsPstnDialogState.None
            },
        )
    }
}

@Composable
private fun PstnPersonasManageTab(
    personas: List<PstnPersona>,
    busy: Boolean,
    onCreate: () -> Unit,
    onEdit: (PstnPersona) -> Unit,
    onDelete: (PstnPersona) -> Unit,
) {
    if (personas.isEmpty()) {
        Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
            FlEmptyState(
                icon = Icons.Rounded.Person,
                title = "暂无个人分身档案",
                subtitle = "预设自称、说话风格与常用背景，AI 代打电话时将以第一人称自然沟通",
                actionLabel = "新建分身",
                onAction = onCreate,
            )
        }
        return
    }

    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(top = 4.dp, bottom = 32.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        item {
            FlSectionHeader(
                title = "本人分身档案（${personas.size}）",
                subtitle = "可为日常、商务、快递等不同场景配置多套人设",
                trailing = {
                    AddAssetPillButton(label = "新建", enabled = !busy, onClick = onCreate)
                },
            )
        }
        items(personas, key = { it.id ?: it.name }) { persona ->
            FlTonalCard(
                modifier = Modifier.fillMaxWidth(),
                contentPadding = PaddingValues(horizontal = 14.dp, vertical = 12.dp),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(modifier = Modifier.weight(1f)) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            Text(
                                text = persona.name.ifBlank { "默认分身" },
                                style = MaterialTheme.typography.titleSmall,
                                fontWeight = FontWeight.SemiBold,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            if (persona.isDefault) {
                                FlTagPill(text = "默认", highlight = true)
                            }
                        }
                        val meta = listOfNotNull(
                            persona.selfName.takeIf { it.isNotBlank() }?.let { "自称：$it" },
                            persona.speakingStyle.takeIf { it.isNotBlank() }?.let { "风格：$it" },
                        ).joinToString(" · ")
                        if (meta.isNotBlank()) {
                            Spacer(modifier = Modifier.height(3.dp))
                            Text(
                                text = meta,
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                        if (persona.background.isNotBlank()) {
                            Spacer(modifier = Modifier.height(4.dp))
                            Text(
                                text = persona.background,
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                    IconButton(onClick = { onEdit(persona) }, enabled = !busy) {
                        Icon(Icons.Rounded.Edit, contentDescription = "编辑分身", modifier = Modifier.size(18.dp))
                    }
                    if (!persona.id.isNullOrBlank()) {
                        IconButton(onClick = { onDelete(persona) }, enabled = !busy) {
                            Icon(
                                imageVector = Icons.Rounded.DeleteOutline,
                                contentDescription = "删除分身",
                                tint = MaterialTheme.colorScheme.error,
                                modifier = Modifier.size(18.dp),
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun PstnContactsManageTab(
    contacts: List<PstnContact>,
    personaMap: Map<String, PstnPersona>,
    busy: Boolean,
    onCreate: () -> Unit,
    onEdit: (PstnContact) -> Unit,
    onDelete: (PstnContact) -> Unit,
) {
    if (contacts.isEmpty()) {
        Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
            FlEmptyState(
                icon = Icons.Rounded.ContactPhone,
                title = "暂无常用通讯录备注",
                subtitle = "记录高频联系人的关系、偏好分身与专属备注，拨号时自动带入上下文",
                actionLabel = "添加联系人",
                onAction = onCreate,
            )
        }
        return
    }

    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(top = 4.dp, bottom = 32.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        item {
            FlSectionHeader(
                title = "常用通讯录与备注（${contacts.size}）",
                subtitle = "支持从手机通讯录导入，仅保存你主动添加的联系人",
                trailing = {
                    AddAssetPillButton(label = "添加", enabled = !busy, onClick = onCreate)
                },
            )
        }
        items(contacts, key = { it.id.ifBlank { it.phoneNumber } }) { contact ->
            val preferredPersona = contact.preferredPersonaId?.let { personaMap[it] }
            FlTonalCard(
                modifier = Modifier.fillMaxWidth(),
                contentPadding = PaddingValues(horizontal = 14.dp, vertical = 12.dp),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(modifier = Modifier.weight(1f)) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            Text(
                                text = buildString {
                                    append(contact.displayName.ifBlank { contact.phoneNumber })
                                    if (contact.nickname.isNotBlank() && contact.nickname != contact.displayName) {
                                        append("（${contact.nickname}）")
                                    }
                                },
                                style = MaterialTheme.typography.titleSmall,
                                fontWeight = FontWeight.SemiBold,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            if (contact.relationship.isNotBlank()) {
                                FlTagPill(text = contact.relationship, highlight = false)
                            }
                        }
                        Spacer(modifier = Modifier.height(3.dp))
                        val phoneLine = buildString {
                            append(contact.phoneNumber)
                            if (contact.callCount > 0) append(" · 已呼叫 ${contact.callCount} 次")
                            if (preferredPersona != null) append(" · 分身：${preferredPersona.name}")
                        }
                        Text(
                            text = phoneLine,
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        if (contact.profileBackground.isNotBlank()) {
                            Spacer(modifier = Modifier.height(4.dp))
                            Text(
                                text = "档案：${contact.profileBackground}",
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                        if (contact.communicationTips.isNotBlank()) {
                            Spacer(modifier = Modifier.height(3.dp))
                            Text(
                                text = "沟通：${contact.communicationTips}",
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.primary,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                        if (contact.notes.isNotBlank()) {
                            Spacer(modifier = Modifier.height(3.dp))
                            Text(
                                text = "备注：${contact.notes}",
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                    IconButton(onClick = { onEdit(contact) }, enabled = !busy) {
                        Icon(Icons.Rounded.Edit, contentDescription = "编辑联系人", modifier = Modifier.size(18.dp))
                    }
                    if (contact.id.isNotBlank()) {
                        IconButton(onClick = { onDelete(contact) }, enabled = !busy) {
                            Icon(
                                imageVector = Icons.Rounded.DeleteOutline,
                                contentDescription = "删除联系人",
                                tint = MaterialTheme.colorScheme.error,
                                modifier = Modifier.size(18.dp),
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun PstnTemplatesManageTab(
    templates: List<PstnCallTemplate>,
    personaMap: Map<String, PstnPersona>,
    busy: Boolean,
    onCreate: () -> Unit,
    onEdit: (PstnCallTemplate) -> Unit,
    onDelete: (PstnCallTemplate) -> Unit,
) {
    if (templates.isEmpty()) {
        Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
            FlEmptyState(
                icon = Icons.Rounded.BookmarkBorder,
                title = "暂无自定义场景模板",
                subtitle = "保存常用代打话术、开场白与绑定分身，发起呼叫时一键套用",
                actionLabel = "新建模板",
                onAction = onCreate,
            )
        }
        return
    }

    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(top = 4.dp, bottom = 32.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        item {
            FlSectionHeader(
                title = "快捷场景模板（${templates.size}）",
                subtitle = "点击外呼面板顶部的场景标签即可一键填入",
                trailing = {
                    AddAssetPillButton(label = "新建", enabled = !busy, onClick = onCreate)
                },
            )
        }
        items(templates, key = { it.id.ifBlank { it.title } }) { template ->
            val boundPersona = template.personaId?.let { personaMap[it] }
            FlTonalCard(
                modifier = Modifier.fillMaxWidth(),
                contentPadding = PaddingValues(horizontal = 14.dp, vertical = 12.dp),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(modifier = Modifier.weight(1f)) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            Text(
                                text = template.title,
                                style = MaterialTheme.typography.titleSmall,
                                fontWeight = FontWeight.SemiBold,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            if (boundPersona != null) {
                                FlTagPill(text = boundPersona.name, highlight = false)
                            }
                        }
                        Spacer(modifier = Modifier.height(3.dp))
                        Text(
                            text = template.objectiveTemplate,
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                        if (template.openingLineTemplate.isNotBlank()) {
                            Spacer(modifier = Modifier.height(3.dp))
                            Text(
                                text = "开场白：${template.openingLineTemplate}",
                                style = MaterialTheme.typography.labelSmall,
                                color = MaterialTheme.colorScheme.primary,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                        if (template.extraContext.isNotBlank()) {
                            Spacer(modifier = Modifier.height(2.dp))
                            Text(
                                text = "补充：${template.extraContext}",
                                style = MaterialTheme.typography.labelSmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                    IconButton(onClick = { onEdit(template) }, enabled = !busy) {
                        Icon(Icons.Rounded.Edit, contentDescription = "编辑模板", modifier = Modifier.size(18.dp))
                    }
                    if (template.id.isNotBlank()) {
                        IconButton(onClick = { onDelete(template) }, enabled = !busy) {
                            Icon(
                                imageVector = Icons.Rounded.DeleteOutline,
                                contentDescription = "删除模板",
                                tint = MaterialTheme.colorScheme.error,
                                modifier = Modifier.size(18.dp),
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun AddAssetPillButton(
    label: String,
    enabled: Boolean,
    onClick: () -> Unit,
) {
    FilledTonalButton(
        onClick = onClick,
        enabled = enabled,
        shape = FlPillShape,
        contentPadding = PaddingValues(horizontal = 12.dp, vertical = 6.dp),
    ) {
        Icon(Icons.Rounded.Add, contentDescription = null, modifier = Modifier.size(16.dp))
        Spacer(modifier = Modifier.width(4.dp))
        Text(label, style = MaterialTheme.typography.labelMedium)
    }
}
