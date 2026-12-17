package com.agentreact.android.ui.settings

import android.Manifest
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.BookmarkBorder
import androidx.compose.material.icons.rounded.ContactPhone
import androidx.compose.material.icons.rounded.Contacts
import androidx.compose.material.icons.rounded.Person
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Checkbox
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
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
import com.agentreact.android.core.contacts.DeviceContactItem
import com.agentreact.android.core.contacts.DeviceContactsRepository
import com.agentreact.android.core.network.PstnCallTemplate
import com.agentreact.android.core.network.PstnContact
import com.agentreact.android.core.network.PstnPersona
import com.agentreact.android.ui.theme.FlFormSheet
import com.agentreact.android.ui.theme.FlInnerShape
import com.agentreact.android.ui.theme.FlPillShape
import com.agentreact.android.ui.theme.FlResizableLazyBox
import com.agentreact.android.ui.voice.PSTN_SPEAKING_STYLE_PRESETS

@Composable
internal fun PstnPersonaEditDialog(
    editing: PstnPersona?,
    defaultWhenEmpty: Boolean,
    busy: Boolean,
    onDismiss: () -> Unit,
    onSave: (
        id: String?,
        name: String,
        selfName: String,
        speakingStyle: String,
        background: String,
        isDefault: Boolean,
    ) -> Unit,
) {
    val initialName = editing?.name.orEmpty()
    val initialSelfName = editing?.selfName.orEmpty()
    val initialStyle = editing?.speakingStyle.orEmpty()
    val initialBg = editing?.background.orEmpty()
    val initialDefault = editing?.isDefault ?: defaultWhenEmpty

    var name by remember(editing?.id) { mutableStateOf(initialName) }
    var selfName by remember(editing?.id) { mutableStateOf(initialSelfName) }
    var speakingStyle by remember(editing?.id) { mutableStateOf(initialStyle) }
    var background by remember(editing?.id) { mutableStateOf(initialBg) }
    var isDefault by remember(editing?.id) { mutableStateOf(initialDefault) }

    val hasUnsavedChanges = name.trim() != initialName.trim() ||
        selfName.trim() != initialSelfName.trim() ||
        speakingStyle.trim() != initialStyle.trim() ||
        background.trim() != initialBg.trim() ||
        isDefault != initialDefault

    FlFormSheet(
        title = if (editing == null) "新建分身档案" else "编辑分身档案",
        subtitle = "配置自称、说话风格与常用背景，通话时自动生效",
        icon = Icons.Rounded.Person,
        confirmLabel = if (editing == null) "创建分身" else "保存分身",
        confirmEnabled = name.isNotBlank(),
        busy = busy,
        hasUnsavedChanges = hasUnsavedChanges,
        onDismiss = onDismiss,
        onConfirm = {
            onSave(
                editing?.id,
                name.trim(),
                selfName.trim(),
                speakingStyle.trim(),
                background.trim(),
                isDefault,
            )
        },
    ) {
        OutlinedTextField(
            value = name,
            onValueChange = { name = it },
            label = { Text("分身名称（必填）") },
            placeholder = { Text("例如：默认分身 / 商务分身 / 快递专用") },
            singleLine = true,
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Next),
            shape = FlInnerShape,
            modifier = Modifier.fillMaxWidth(),
        )
        OutlinedTextField(
            value = selfName,
            onValueChange = { selfName = it },
            label = { Text("你的自称") },
            placeholder = { Text("例如：王先生 / 祖耀 / 张经理") },
            singleLine = true,
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Next),
            shape = FlInnerShape,
            modifier = Modifier.fillMaxWidth(),
        )
        OutlinedTextField(
            value = speakingStyle,
            onValueChange = { speakingStyle = it },
            label = { Text("说话风格") },
            placeholder = { Text("例如：随和简洁、直接说重点") },
            singleLine = true,
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Next),
            shape = FlInnerShape,
            modifier = Modifier.fillMaxWidth(),
        )
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .horizontalScroll(rememberScrollState()),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            PSTN_SPEAKING_STYLE_PRESETS.forEach { preset ->
                FilterChip(
                    selected = speakingStyle.trim() == preset,
                    onClick = { speakingStyle = preset },
                    label = { Text(preset, style = MaterialTheme.typography.labelSmall) },
                )
            }
        }
        OutlinedTextField(
            value = background,
            onValueChange = { background = it },
            label = { Text("常用背景信息（选填）") },
            placeholder = { Text("例如：住址门牌、快递柜位置、预约偏好等") },
            minLines = 2,
            maxLines = 4,
            shape = FlInnerShape,
            modifier = Modifier.fillMaxWidth(),
        )
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .clickable { isDefault = !isDefault },
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Checkbox(
                checked = isDefault,
                onCheckedChange = { isDefault = it },
            )
            Text(
                text = "设为默认分身",
                style = MaterialTheme.typography.bodyMedium,
            )
        }
    }
}

@Composable
internal fun PstnContactEditDialog(
    editing: PstnContact?,
    personas: List<PstnPersona>,
    contactsRepository: DeviceContactsRepository,
    busy: Boolean,
    onDismiss: () -> Unit,
    onSave: (
        id: String?,
        displayName: String,
        phoneNumber: String,
        nickname: String,
        relationship: String,
        profileBackground: String,
        communicationTips: String,
        notes: String,
        preferredPersonaId: String?,
    ) -> Unit,
) {
    val initialDisplayName = editing?.displayName.orEmpty()
    val initialPhone = editing?.phoneNumber.orEmpty()
    val initialNickname = editing?.nickname.orEmpty()
    val initialRelation = editing?.relationship.orEmpty()
    val initialProfileBackground = editing?.profileBackground.orEmpty()
    val initialCommunicationTips = editing?.communicationTips.orEmpty()
    val initialNotes = editing?.notes.orEmpty()
    val initialPersonaId = editing?.preferredPersonaId

    var displayName by remember(editing?.id) { mutableStateOf(initialDisplayName) }
    var phoneNumber by remember(editing?.id) { mutableStateOf(initialPhone) }
    var nickname by remember(editing?.id) { mutableStateOf(initialNickname) }
    var relationship by remember(editing?.id) { mutableStateOf(initialRelation) }
    var profileBackground by remember(editing?.id) { mutableStateOf(initialProfileBackground) }
    var communicationTips by remember(editing?.id) { mutableStateOf(initialCommunicationTips) }
    var notes by remember(editing?.id) { mutableStateOf(initialNotes) }
    var preferredPersonaId by remember(editing?.id) { mutableStateOf(initialPersonaId) }
    var showDevicePicker by remember { mutableStateOf(false) }

    val cleanPhone = remember(phoneNumber) { DeviceContactsRepository.normalizePhoneForDial(phoneNumber) }
    val hasUnsavedChanges = displayName.trim() != initialDisplayName.trim() ||
        phoneNumber.trim() != initialPhone.trim() ||
        nickname.trim() != initialNickname.trim() ||
        relationship.trim() != initialRelation.trim() ||
        profileBackground.trim() != initialProfileBackground.trim() ||
        communicationTips.trim() != initialCommunicationTips.trim() ||
        notes.trim() != initialNotes.trim() ||
        preferredPersonaId != initialPersonaId

    FlFormSheet(
        title = if (editing == null) "新建对方信息档案" else "编辑对方信息档案",
        subtitle = "记录对方称呼、关系、背景习惯与沟通风格，通话时自动带入上下文",
        icon = Icons.Rounded.ContactPhone,
        confirmLabel = if (editing == null) "添加到通讯录" else "保存档案",
        confirmEnabled = cleanPhone.isNotEmpty(),
        busy = busy,
        hasUnsavedChanges = hasUnsavedChanges,
        onDismiss = onDismiss,
        onConfirm = {
            onSave(
                editing?.id,
                displayName.trim().ifBlank { cleanPhone },
                cleanPhone,
                nickname.trim(),
                relationship.trim(),
                profileBackground.trim(),
                communicationTips.trim(),
                notes.trim(),
                preferredPersonaId,
            )
        },
    ) {
        if (editing == null) {
            OutlinedButton(
                onClick = { showDevicePicker = true },
                shape = FlPillShape,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Icon(
                    imageVector = Icons.Rounded.Contacts,
                    contentDescription = null,
                    modifier = Modifier.size(16.dp),
                )
                Spacer(modifier = Modifier.width(6.dp))
                Text("从手机通讯录选择导入")
            }
        }
        OutlinedTextField(
            value = displayName,
            onValueChange = { displayName = it },
            label = { Text("姓名 / 备注名") },
            placeholder = { Text("例如：邓策文 / 顺丰张师傅") },
            singleLine = true,
            keyboardOptions = KeyboardOptions(
                keyboardType = KeyboardType.Text,
                imeAction = ImeAction.Next,
            ),
            shape = FlInnerShape,
            modifier = Modifier.fillMaxWidth(),
        )
        OutlinedTextField(
            value = phoneNumber,
            onValueChange = { phoneNumber = it },
            label = { Text("电话号码（必填）") },
            placeholder = { Text("例如：13800138000") },
            singleLine = true,
            keyboardOptions = KeyboardOptions(
                keyboardType = KeyboardType.Phone,
                imeAction = ImeAction.Next,
            ),
            shape = FlInnerShape,
            modifier = Modifier.fillMaxWidth(),
        )
        OutlinedTextField(
            value = nickname,
            onValueChange = { nickname = it },
            label = { Text("平时称呼 / 外号（选填）") },
            placeholder = { Text("例如：文子哥 / 老黄 / 张师傅") },
            singleLine = true,
            keyboardOptions = KeyboardOptions(
                keyboardType = KeyboardType.Text,
                imeAction = ImeAction.Next,
            ),
            shape = FlInnerShape,
            modifier = Modifier.fillMaxWidth(),
        )
        OutlinedTextField(
            value = relationship,
            onValueChange = { relationship = it },
            label = { Text("与我的关系") },
            placeholder = { Text("例如：发小 / 大学同学 / 快递员 / 物业管家") },
            singleLine = true,
            keyboardOptions = KeyboardOptions(
                keyboardType = KeyboardType.Text,
                imeAction = ImeAction.Next,
            ),
            shape = FlInnerShape,
            modifier = Modifier.fillMaxWidth(),
        )
        OutlinedTextField(
            value = profileBackground,
            onValueChange = { profileBackground = it },
            label = { Text("对方信息档案（职业、常住地、作息、爱好、常去地点、共同经历）") },
            placeholder = { Text("例如：住天河区，平时六点半下班，常一起去奥体羽毛球馆打球") },
            minLines = 2,
            maxLines = 5,
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Text),
            shape = FlInnerShape,
            modifier = Modifier.fillMaxWidth(),
        )
        OutlinedTextField(
            value = communicationTips,
            onValueChange = { communicationTips = it },
            label = { Text("沟通风格与注意事项（选填）") },
            placeholder = { Text("例如：熟人随意互怼口吻，直接说时间地点别太客套") },
            minLines = 2,
            maxLines = 4,
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Text),
            shape = FlInnerShape,
            modifier = Modifier.fillMaxWidth(),
        )
        if (personas.isNotEmpty()) {
            PersonaChipSelector(
                label = "偏好分身（呼叫此人时自动选用）",
                unselectedLabel = "使用默认分身",
                personas = personas,
                selectedPersonaId = preferredPersonaId,
                onSelect = { preferredPersonaId = it },
            )
        }
        OutlinedTextField(
            value = notes,
            onValueChange = { notes = it },
            label = { Text("专属备注（选填）") },
            placeholder = { Text("例如：默认放门口鞋柜，无需电话二次确认") },
            minLines = 2,
            maxLines = 4,
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Text),
            shape = FlInnerShape,
            modifier = Modifier.fillMaxWidth(),
        )
    }

    if (showDevicePicker) {
        DeviceContactImportDialog(
            contactsRepository = contactsRepository,
            onPick = { picked ->
                displayName = picked.displayName
                phoneNumber = picked.phoneNumber
                showDevicePicker = false
            },
            onDismiss = { showDevicePicker = false },
        )
    }
}

@Composable
internal fun PstnTemplateEditDialog(
    editing: PstnCallTemplate?,
    personas: List<PstnPersona>,
    busy: Boolean,
    onDismiss: () -> Unit,
    onSave: (
        id: String?,
        title: String,
        objectiveTemplate: String,
        openingLineTemplate: String,
        extraContext: String,
        personaId: String?,
    ) -> Unit,
) {
    val initialTitle = editing?.title.orEmpty()
    val initialObjective = editing?.objectiveTemplate.orEmpty()
    val initialOpening = editing?.openingLineTemplate.orEmpty()
    val initialExtra = editing?.extraContext.orEmpty()
    val initialPersonaId = editing?.personaId

    var title by remember(editing?.id) { mutableStateOf(initialTitle) }
    var objective by remember(editing?.id) { mutableStateOf(initialObjective) }
    var openingLine by remember(editing?.id) { mutableStateOf(initialOpening) }
    var extraContext by remember(editing?.id) { mutableStateOf(initialExtra) }
    var personaId by remember(editing?.id) { mutableStateOf(initialPersonaId) }

    val hasUnsavedChanges = title.trim() != initialTitle.trim() ||
        objective.trim() != initialObjective.trim() ||
        openingLine.trim() != initialOpening.trim() ||
        extraContext.trim() != initialExtra.trim() ||
        personaId != initialPersonaId

    FlFormSheet(
        title = if (editing == null) "新建场景模板" else "编辑场景模板",
        subtitle = "在代打电话面板一键套用目标、开场白与绑定分身",
        icon = Icons.Rounded.BookmarkBorder,
        confirmLabel = if (editing == null) "创建模板" else "保存模板",
        confirmEnabled = title.isNotBlank() && objective.isNotBlank(),
        busy = busy,
        hasUnsavedChanges = hasUnsavedChanges,
        onDismiss = onDismiss,
        onConfirm = {
            onSave(
                editing?.id,
                title.trim(),
                objective.trim(),
                openingLine.trim(),
                extraContext.trim(),
                personaId,
            )
        },
    ) {
        OutlinedTextField(
            value = title,
            onValueChange = { title = it },
            label = { Text("模板名称（必填）") },
            placeholder = { Text("例如：快递放鞋柜 / 餐厅订座") },
            singleLine = true,
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Next),
            shape = FlInnerShape,
            modifier = Modifier.fillMaxWidth(),
        )
        OutlinedTextField(
            value = objective,
            onValueChange = { objective = it },
            label = { Text("沟通目标模板（必填）") },
            placeholder = { Text("例如：告诉对方把包裹放门口鞋柜上，到了发条短信") },
            minLines = 2,
            maxLines = 4,
            shape = FlInnerShape,
            modifier = Modifier.fillMaxWidth(),
        )
        OutlinedTextField(
            value = openingLine,
            onValueChange = { openingLine = it },
            label = { Text("默认开场白（选填）") },
            placeholder = { Text("留空则由 AI 按分身语气生成") },
            minLines = 1,
            maxLines = 3,
            shape = FlInnerShape,
            modifier = Modifier.fillMaxWidth(),
        )
        OutlinedTextField(
            value = extraContext,
            onValueChange = { extraContext = it },
            label = { Text("补充说明（选填）") },
            placeholder = { Text("例如：家里没人，不要按门铃") },
            minLines = 1,
            maxLines = 3,
            shape = FlInnerShape,
            modifier = Modifier.fillMaxWidth(),
        )
        if (personas.isNotEmpty()) {
            PersonaChipSelector(
                label = "绑定分身（套用模板时自动切换）",
                unselectedLabel = "不指定",
                personas = personas,
                selectedPersonaId = personaId,
                onSelect = { personaId = it },
            )
        }
    }
}

@Composable
private fun PersonaChipSelector(
    label: String,
    unselectedLabel: String,
    personas: List<PstnPersona>,
    selectedPersonaId: String?,
    onSelect: (String?) -> Unit,
) {
    Text(
        text = label,
        style = MaterialTheme.typography.labelMedium,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
    )
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .horizontalScroll(rememberScrollState()),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        FilterChip(
            selected = selectedPersonaId == null,
            onClick = { onSelect(null) },
            label = { Text(unselectedLabel, style = MaterialTheme.typography.labelSmall) },
        )
        personas.forEach { persona ->
            val pid = persona.id
            if (!pid.isNullOrBlank()) {
                FilterChip(
                    selected = selectedPersonaId == pid,
                    onClick = { onSelect(pid) },
                    label = { Text(persona.name.ifBlank { "未命名" }, style = MaterialTheme.typography.labelSmall) },
                )
            }
        }
    }
}

@Composable
internal fun DeviceContactImportDialog(
    contactsRepository: DeviceContactsRepository,
    onPick: (DeviceContactItem) -> Unit,
    onDismiss: () -> Unit,
) {
    var hasPermission by remember { mutableStateOf(contactsRepository.hasContactsPermission()) }
    var query by remember { mutableStateOf("") }
    var results by remember { mutableStateOf<List<DeviceContactItem>>(emptyList()) }

    val permissionLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.RequestPermission(),
    ) { granted ->
        hasPermission = granted || contactsRepository.hasContactsPermission()
    }

    LaunchedEffect(hasPermission, query) {
        results = if (hasPermission) {
            contactsRepository.searchContacts(query = query, limit = 50)
        } else {
            emptyList()
        }
    }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("从手机通讯录导入", fontWeight = FontWeight.SemiBold) },
        text = {
            Column(
                modifier = Modifier.fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                if (!hasPermission) {
                    Text(
                        text = "需要通讯录只读权限以按需查找联系人号码（不会批量上传手机通讯录）。",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    OutlinedButton(
                        onClick = { permissionLauncher.launch(Manifest.permission.READ_CONTACTS) },
                        shape = FlPillShape,
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Text("授权读取通讯录")
                    }
                } else {
                    OutlinedTextField(
                        value = query,
                        onValueChange = { query = it },
                        placeholder = { Text("搜索姓名或手机号") },
                        leadingIcon = {
                            Icon(Icons.Rounded.Search, contentDescription = null, modifier = Modifier.size(18.dp))
                        },
                        singleLine = true,
                        shape = FlInnerShape,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    if (results.isEmpty()) {
                        Text(
                            text = "未找到匹配的联系人",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.padding(vertical = 8.dp),
                        )
                    } else {
                        FlResizableLazyBox(
                            minHeight = 140.dp,
                            defaultHeight = 260.dp,
                            maxHeight = 460.dp,
                            showFrame = false,
                            containerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
                            contentPadding = PaddingValues(0.dp),
                            verticalArrangement = Arrangement.spacedBy(0.dp),
                        ) {
                            items(results, key = { "${it.id}_${it.phoneNumber}" }) { item ->
                                Column(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .clickable { onPick(item) }
                                        .padding(vertical = 8.dp, horizontal = 4.dp),
                                ) {
                                    Text(
                                        text = item.displayName,
                                        style = MaterialTheme.typography.bodyMedium,
                                        fontWeight = FontWeight.Medium,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                    Text(
                                        text = item.phoneNumber,
                                        style = MaterialTheme.typography.bodySmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                }
                                HorizontalDivider(
                                    color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.35f),
                                )
                            }
                        }
                    }
                }
            }
        },
        confirmButton = {},
        dismissButton = {
            TextButton(onClick = onDismiss) {
                Text("关闭")
            }
        },
    )
}
