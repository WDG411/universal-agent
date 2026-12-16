package com.agentreact.android.ui.settings

import android.Manifest
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Contacts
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
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentreact.android.core.contacts.DeviceContactItem
import com.agentreact.android.core.contacts.DeviceContactsRepository
import com.agentreact.android.core.network.PstnCallTemplate
import com.agentreact.android.core.network.PstnContact
import com.agentreact.android.core.network.PstnPersona
import com.agentreact.android.ui.theme.FlInnerShape
import com.agentreact.android.ui.theme.FlPillShape

private val PSTN_STYLE_PRESETS = listOf(
    "随和简洁",
    "礼貌客气",
    "干脆直接",
    "熟人自然",
    "商务正式",
)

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
    var name by remember(editing?.id) { mutableStateOf(editing?.name.orEmpty()) }
    var selfName by remember(editing?.id) { mutableStateOf(editing?.selfName.orEmpty()) }
    var speakingStyle by remember(editing?.id) { mutableStateOf(editing?.speakingStyle.orEmpty()) }
    var background by remember(editing?.id) { mutableStateOf(editing?.background.orEmpty()) }
    var isDefault by remember(editing?.id) { mutableStateOf(editing?.isDefault ?: defaultWhenEmpty) }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = {
            Text(
                text = if (editing == null) "新建分身档案" else "编辑分身档案",
                fontWeight = FontWeight.SemiBold,
            )
        },
        text = {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(max = 420.dp)
                    .verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                OutlinedTextField(
                    value = name,
                    onValueChange = { name = it },
                    label = { Text("分身名称") },
                    placeholder = { Text("例如：日常默认 / 商务正式 / 快递外卖") },
                    singleLine = true,
                    shape = FlInnerShape,
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = selfName,
                    onValueChange = { selfName = it },
                    label = { Text("对外自称") },
                    placeholder = { Text("例如：王先生 / 小王") },
                    singleLine = true,
                    shape = FlInnerShape,
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = speakingStyle,
                    onValueChange = { speakingStyle = it },
                    label = { Text("说话风格") },
                    placeholder = { Text("例如：随和简洁、少用客套话") },
                    singleLine = true,
                    shape = FlInnerShape,
                    modifier = Modifier.fillMaxWidth(),
                )
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .horizontalScroll(rememberScrollState()),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    PSTN_STYLE_PRESETS.forEach { preset ->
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
                    label = { Text("个人背景与常用事实") },
                    placeholder = { Text("例如：常住地址、收件习惯、称呼忌讳等") },
                    minLines = 2,
                    maxLines = 5,
                    shape = FlInnerShape,
                    modifier = Modifier.fillMaxWidth(),
                )
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    modifier = Modifier
                        .fillMaxWidth()
                        .clickable { isDefault = !isDefault },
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
        },
        confirmButton = {
            TextButton(
                enabled = !busy && name.isNotBlank(),
                onClick = {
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
                Text("保存", fontWeight = FontWeight.SemiBold)
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) {
                Text("取消")
            }
        },
    )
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
        relationship: String,
        notes: String,
        preferredPersonaId: String?,
    ) -> Unit,
) {
    var displayName by remember(editing?.id) { mutableStateOf(editing?.displayName.orEmpty()) }
    var phoneNumber by remember(editing?.id) { mutableStateOf(editing?.phoneNumber.orEmpty()) }
    var relationship by remember(editing?.id) { mutableStateOf(editing?.relationship.orEmpty()) }
    var notes by remember(editing?.id) { mutableStateOf(editing?.notes.orEmpty()) }
    var preferredPersonaId by remember(editing?.id) { mutableStateOf(editing?.preferredPersonaId) }
    var showDevicePicker by remember { mutableStateOf(false) }

    val cleanPhone = remember(phoneNumber) { DeviceContactsRepository.normalizePhoneForDial(phoneNumber) }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = {
            Text(
                text = if (editing == null) "新建常用联系人" else "编辑联系人备注",
                fontWeight = FontWeight.SemiBold,
            )
        },
        text = {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(max = 440.dp)
                    .verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(10.dp),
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
                    label = { Text("姓名 / 称呼") },
                    placeholder = { Text("例如：顺丰张师傅 / 物业前台") },
                    singleLine = true,
                    shape = FlInnerShape,
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = phoneNumber,
                    onValueChange = { phoneNumber = it },
                    label = { Text("电话号码") },
                    placeholder = { Text("例如：13800138000") },
                    singleLine = true,
                    shape = FlInnerShape,
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = relationship,
                    onValueChange = { relationship = it },
                    label = { Text("关系标签") },
                    placeholder = { Text("例如：快递员 / 物业管家 / 客户经理") },
                    singleLine = true,
                    shape = FlInnerShape,
                    modifier = Modifier.fillMaxWidth(),
                )
                if (personas.isNotEmpty()) {
                    Text(
                        text = "偏好分身（呼叫此人时自动选用）",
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
                            selected = preferredPersonaId == null,
                            onClick = { preferredPersonaId = null },
                            label = { Text("跟随默认", style = MaterialTheme.typography.labelSmall) },
                        )
                        personas.forEach { persona ->
                            val pid = persona.id
                            if (!pid.isNullOrBlank()) {
                                FilterChip(
                                    selected = preferredPersonaId == pid,
                                    onClick = { preferredPersonaId = pid },
                                    label = { Text(persona.name.ifBlank { "未命名" }, style = MaterialTheme.typography.labelSmall) },
                                )
                            }
                        }
                    }
                }
                OutlinedTextField(
                    value = notes,
                    onValueChange = { notes = it },
                    label = { Text("专属备注") },
                    placeholder = { Text("例如：默认放门口鞋柜，无需二次确认") },
                    minLines = 2,
                    maxLines = 4,
                    shape = FlInnerShape,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        },
        confirmButton = {
            TextButton(
                enabled = !busy && cleanPhone.length >= 3,
                onClick = {
                    onSave(
                        editing?.id,
                        displayName.trim().ifBlank { cleanPhone },
                        cleanPhone,
                        relationship.trim(),
                        notes.trim(),
                        preferredPersonaId,
                    )
                },
            ) {
                Text("保存", fontWeight = FontWeight.SemiBold)
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) {
                Text("取消")
            }
        },
    )

    if (showDevicePicker) {
        DeviceContactImportDialog(
            contactsRepository = contactsRepository,
            onPick = { item ->
                displayName = item.displayName
                phoneNumber = item.phoneNumber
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
    var title by remember(editing?.id) { mutableStateOf(editing?.title.orEmpty()) }
    var objective by remember(editing?.id) { mutableStateOf(editing?.objectiveTemplate.orEmpty()) }
    var openingLine by remember(editing?.id) { mutableStateOf(editing?.openingLineTemplate.orEmpty()) }
    var extraContext by remember(editing?.id) { mutableStateOf(editing?.extraContext.orEmpty()) }
    var personaId by remember(editing?.id) { mutableStateOf(editing?.personaId) }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = {
            Text(
                text = if (editing == null) "新建场景模板" else "编辑场景模板",
                fontWeight = FontWeight.SemiBold,
            )
        },
        text = {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(max = 440.dp)
                    .verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                OutlinedTextField(
                    value = title,
                    onValueChange = { title = it },
                    label = { Text("模板名称") },
                    placeholder = { Text("例如：顺丰放鞋柜 / 餐厅订座") },
                    singleLine = true,
                    shape = FlInnerShape,
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = objective,
                    onValueChange = { objective = it },
                    label = { Text("通话目标（必填）") },
                    placeholder = { Text("例如：告诉对方把快递直接放门口鞋柜，到了发短信") },
                    minLines = 2,
                    maxLines = 4,
                    shape = FlInnerShape,
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = openingLine,
                    onValueChange = { openingLine = it },
                    label = { Text("预设开场白（选填）") },
                    placeholder = { Text("留空则拨打前由模型自动润色生成") },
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
                    Text(
                        text = "绑定分身（套用模板时自动切换）",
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
                            selected = personaId == null,
                            onClick = { personaId = null },
                            label = { Text("不指定", style = MaterialTheme.typography.labelSmall) },
                        )
                        personas.forEach { persona ->
                            val pid = persona.id
                            if (!pid.isNullOrBlank()) {
                                FilterChip(
                                    selected = personaId == pid,
                                    onClick = { personaId = pid },
                                    label = { Text(persona.name.ifBlank { "未命名" }, style = MaterialTheme.typography.labelSmall) },
                                )
                            }
                        }
                    }
                }
            }
        },
        confirmButton = {
            TextButton(
                enabled = !busy && title.isNotBlank() && objective.isNotBlank(),
                onClick = {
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
                Text("保存", fontWeight = FontWeight.SemiBold)
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) {
                Text("取消")
            }
        },
    )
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
                            text = "未找到匹配的手机联系人",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.padding(vertical = 12.dp),
                        )
                    } else {
                        LazyColumn(
                            modifier = Modifier
                                .fillMaxWidth()
                                .heightIn(max = 280.dp),
                        ) {
                            items(results, key = { "${it.id}_${it.phoneNumber}" }) { item ->
                                Column(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .clickable { onPick(item) }
                                        .padding(vertical = 8.dp),
                                ) {
                                    Text(
                                        text = item.displayName,
                                        style = MaterialTheme.typography.bodyMedium,
                                        fontWeight = FontWeight.Medium,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                    Spacer(modifier = Modifier.height(2.dp))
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
        confirmButton = {
            TextButton(onClick = onDismiss) {
                Text("关闭")
            }
        },
    )
}
