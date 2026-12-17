package com.agentreact.android.ui.voice

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.BookmarkAdd
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.ContactPhone
import androidx.compose.material.icons.rounded.ExpandLess
import androidx.compose.material.icons.rounded.ExpandMore
import androidx.compose.material.icons.rounded.History
import androidx.compose.material.icons.rounded.Replay
import androidx.compose.material3.AssistChip
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.InputChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentreact.android.core.contacts.DeviceContactsRepository
import com.agentreact.android.core.network.PstnCallRecord
import com.agentreact.android.core.network.PstnCallTemplate
import com.agentreact.android.core.network.PstnContact
import com.agentreact.android.ui.theme.FlInnerShape
import com.agentreact.android.ui.theme.FlPillShape

private data class BuiltinPstnTemplate(
    val title: String,
    val objective: String,
    val extraContext: String = "",
)

private val BUILTIN_TEMPLATES = listOf(
    BuiltinPstnTemplate(
        title = "快递放门口",
        objective = "告诉对方把快递直接放门口鞋柜上，到了发条短信就行",
        extraContext = "家里没人，不要按门铃",
    ),
    BuiltinPstnTemplate(
        title = "餐厅订座",
        objective = "预订今天晚上七点两位靠窗的位置",
        extraContext = "如果没有七点，六点半或七点半也可以",
    ),
    BuiltinPstnTemplate(
        title = "预约改期",
        objective = "沟通把原定预约改到明天下午方便的时间",
    ),
    BuiltinPstnTemplate(
        title = "外卖放前台",
        objective = "告诉骑手外卖直接放楼下前台/外卖柜，到了点送达即可",
    ),
)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun PstnQuickTemplatesSection(
    savedTemplates: List<PstnCallTemplate>,
    currentObjective: String,
    currentOpeningLine: String,
    currentExtraContext: String,
    selectedPersonaId: String?,
    isSaving: Boolean,
    onApplyTemplate: (objective: String, openingLine: String, extraContext: String, personaId: String?) -> Unit,
    onSaveTemplate: (
        title: String,
        objectiveTemplate: String,
        openingLineTemplate: String,
        extraContext: String,
        personaId: String?,
    ) -> Unit,
    onDeleteTemplate: (String) -> Unit,
) {
    var showSaveBox by remember { mutableStateOf(false) }
    var newTitle by remember { mutableStateOf("") }

    Column(verticalArrangement = Arrangement.spacedBy(6.dp), modifier = Modifier.fillMaxWidth()) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            modifier = Modifier.fillMaxWidth(),
        ) {
            Text(
                text = "快捷场景模板",
                style = MaterialTheme.typography.labelMedium,
                fontWeight = FontWeight.SemiBold,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.weight(1f),
            )
            if (currentObjective.isNotBlank()) {
                AssistChip(
                    onClick = { showSaveBox = !showSaveBox },
                    leadingIcon = {
                        Icon(
                            imageVector = Icons.Rounded.BookmarkAdd,
                            contentDescription = null,
                            modifier = Modifier.size(15.dp),
                        )
                    },
                    label = { Text("存为模板", style = MaterialTheme.typography.labelSmall) },
                )
            }
        }

        Row(
            modifier = Modifier
                .fillMaxWidth()
                .horizontalScroll(rememberScrollState()),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            savedTemplates.forEach { tpl ->
                InputChip(
                    selected = false,
                    onClick = {
                        onApplyTemplate(
                            tpl.objectiveTemplate,
                            tpl.openingLineTemplate,
                            tpl.extraContext,
                            tpl.personaId,
                        )
                    },
                    label = { Text(tpl.title, style = MaterialTheme.typography.labelSmall) },
                    trailingIcon = {
                        Icon(
                            imageVector = Icons.Rounded.Close,
                            contentDescription = "删除模板",
                            modifier = Modifier
                                .size(14.dp)
                                .clickable { onDeleteTemplate(tpl.id) },
                        )
                    },
                )
            }
            BUILTIN_TEMPLATES.forEach { preset ->
                AssistChip(
                    onClick = {
                        onApplyTemplate(preset.objective, "", preset.extraContext, null)
                    },
                    label = { Text(preset.title, style = MaterialTheme.typography.labelSmall) },
                )
            }
        }

        AnimatedVisibility(visible = showSaveBox) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                OutlinedTextField(
                    value = newTitle,
                    onValueChange = { newTitle = it },
                    placeholder = { Text("输入模板名称，如：顺丰放鞋柜") },
                    singleLine = true,
                    shape = FlInnerShape,
                    modifier = Modifier.weight(1f),
                )
                FilledTonalButton(
                    onClick = {
                        onSaveTemplate(
                            newTitle,
                            currentObjective,
                            currentOpeningLine,
                            currentExtraContext,
                            selectedPersonaId,
                        )
                        newTitle = ""
                        showSaveBox = false
                    },
                    enabled = !isSaving && newTitle.isNotBlank() && currentObjective.isNotBlank(),
                    shape = FlPillShape,
                ) {
                    Text("保存")
                }
            }
        }
    }
}

@Composable
internal fun PstnContactNoteCard(
    phoneNumber: String,
    contactName: String,
    contacts: List<PstnContact>,
    selectedPersonaId: String?,
    isSaving: Boolean,
    onSaveContact: (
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
    val normalized = remember(phoneNumber) { DeviceContactsRepository.normalizePhoneForDial(phoneNumber) }
    if (normalized.length < 5) return

    val matched = remember(normalized, contacts) {
        contacts.firstOrNull {
            DeviceContactsRepository.normalizePhoneForDial(it.phoneNumber) == normalized
        }
    }

    var expanded by remember(normalized) { mutableStateOf(false) }
    var nickname by remember(normalized, matched?.updatedAt) {
        mutableStateOf(matched?.nickname.orEmpty())
    }
    var relationship by remember(normalized, matched?.updatedAt) {
        mutableStateOf(matched?.relationship.orEmpty())
    }
    var profileBackground by remember(normalized, matched?.updatedAt) {
        mutableStateOf(matched?.profileBackground.orEmpty())
    }
    var communicationTips by remember(normalized, matched?.updatedAt) {
        mutableStateOf(matched?.communicationTips.orEmpty())
    }
    var notes by remember(normalized, matched?.updatedAt) {
        mutableStateOf(matched?.notes.orEmpty())
    }

    val summaryParts = remember(matched) {
        buildList {
            if (!matched?.nickname.isNullOrBlank()) add("称呼：${matched?.nickname}")
            if (!matched?.relationship.isNullOrBlank()) add(matched!!.relationship)
            if (!matched?.profileBackground.isNullOrBlank()) add(matched!!.profileBackground)
            if (!matched?.communicationTips.isNullOrBlank()) add(matched!!.communicationTips)
            if (!matched?.notes.isNullOrBlank()) add(matched!!.notes)
        }
    }
    val summary = when {
        matched == null -> "未建立对方信息档案 · 点击补充称呼、背景、常去地点与沟通风格"
        summaryParts.isNotEmpty() -> summaryParts.joinToString(" · ")
        else -> "已呼叫 ${matched.callCount} 次 · 点击补充对方信息档案"
    }

    Surface(
        shape = FlInnerShape,
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.55f)),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(modifier = Modifier.fillMaxWidth()) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(FlInnerShape)
                    .clickable { expanded = !expanded }
                    .padding(horizontal = 12.dp, vertical = 9.dp),
            ) {
                Icon(
                    imageVector = Icons.Rounded.ContactPhone,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.primary,
                    modifier = Modifier.size(16.dp),
                )
                Spacer(modifier = Modifier.width(8.dp))
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = "对方信息档案（通话时自动带入上下文）",
                        style = MaterialTheme.typography.labelMedium,
                        fontWeight = FontWeight.SemiBold,
                    )
                    Text(
                        text = summary,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                Icon(
                    imageVector = if (expanded) Icons.Rounded.ExpandLess else Icons.Rounded.ExpandMore,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }

            AnimatedVisibility(visible = expanded) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(start = 12.dp, end = 12.dp, bottom = 10.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    OutlinedTextField(
                        value = nickname,
                        onValueChange = { nickname = it },
                        label = { Text("平时称呼 / 外号") },
                        placeholder = { Text("例如：文子哥 / 老黄 / 张师傅") },
                        singleLine = true,
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Text),
                        shape = FlInnerShape,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    OutlinedTextField(
                        value = relationship,
                        onValueChange = { relationship = it },
                        label = { Text("关系标签") },
                        placeholder = { Text("例如：发小 / 大学同学 / 顺丰快递员") },
                        singleLine = true,
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Text),
                        shape = FlInnerShape,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    OutlinedTextField(
                        value = profileBackground,
                        onValueChange = { profileBackground = it },
                        label = { Text("对方背景档案（职业、常去地点、习惯、共同经历等）") },
                        placeholder = { Text("例如：住天河，下班一般七点，常一起去奥体打羽毛球") },
                        minLines = 2,
                        maxLines = 4,
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Text),
                        shape = FlInnerShape,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    OutlinedTextField(
                        value = communicationTips,
                        onValueChange = { communicationTips = it },
                        label = { Text("沟通风格与注意事项") },
                        placeholder = { Text("例如：熟人随意互怼口吻，直接约时间别太客套") },
                        minLines = 1,
                        maxLines = 3,
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Text),
                        shape = FlInnerShape,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    OutlinedTextField(
                        value = notes,
                        onValueChange = { notes = it },
                        label = { Text("专属备注（选填）") },
                        placeholder = { Text("例如：默认放门口鞋柜，无需二次确认") },
                        minLines = 1,
                        maxLines = 3,
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Text),
                        shape = FlInnerShape,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.End,
                    ) {
                        FilledTonalButton(
                            onClick = {
                                onSaveContact(
                                    contactName.ifBlank { matched?.displayName ?: normalized },
                                    normalized,
                                    nickname,
                                    relationship,
                                    profileBackground,
                                    communicationTips,
                                    notes,
                                    selectedPersonaId,
                                )
                                expanded = false
                            },
                            enabled = !isSaving && (
                                nickname.isNotBlank() ||
                                    relationship.isNotBlank() ||
                                    profileBackground.isNotBlank() ||
                                    communicationTips.isNotBlank() ||
                                    notes.isNotBlank()
                                ),
                            shape = FlPillShape,
                        ) {
                            Text("保存对方档案")
                        }
                    }
                }
            }
        }
    }
}

@Composable
internal fun PstnRecentCallsSection(
    recentCalls: List<PstnCallRecord>,
    onSelectForRedial: (PstnCallRecord) -> Unit,
) {
    if (recentCalls.isEmpty()) return
    var expanded by remember { mutableStateOf(false) }

    Surface(
        shape = FlInnerShape,
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.55f)),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(modifier = Modifier.fillMaxWidth()) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(FlInnerShape)
                    .clickable { expanded = !expanded }
                    .padding(horizontal = 12.dp, vertical = 9.dp),
            ) {
                Icon(
                    imageVector = Icons.Rounded.History,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.primary,
                    modifier = Modifier.size(16.dp),
                )
                Spacer(modifier = Modifier.width(8.dp))
                Text(
                    text = "最近代打记录（${recentCalls.size} 条 · 点击一键重拨）",
                    style = MaterialTheme.typography.labelMedium,
                    fontWeight = FontWeight.SemiBold,
                    modifier = Modifier.weight(1f),
                )
                Icon(
                    imageVector = if (expanded) Icons.Rounded.ExpandLess else Icons.Rounded.ExpandMore,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }

            AnimatedVisibility(visible = expanded) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(start = 10.dp, end = 10.dp, bottom = 10.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    recentCalls.take(8).forEach { call ->
                        val title = call.contactName.ifBlank { call.phoneNumber }
                        val secs = (call.durationMs / 1000L).coerceAtLeast(0L)
                        val statusTag = when (call.status) {
                            "ended" -> if (secs > 0) "已接通 ${secs}s" else "已结束"
                            "failed" -> "未接通"
                            else -> call.status
                        }
                        Surface(
                            shape = FlInnerShape,
                            color = MaterialTheme.colorScheme.surface,
                            border = BorderStroke(0.6.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.45f)),
                            modifier = Modifier
                                .fillMaxWidth()
                                .clip(FlInnerShape),
                        ) {
                            Column(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(horizontal = 10.dp, vertical = 8.dp),
                                verticalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                Row(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .clickable {
                                            onSelectForRedial(call)
                                            expanded = false
                                        },
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Column(modifier = Modifier.weight(1f)) {
                                        Row(
                                            verticalAlignment = Alignment.CenterVertically,
                                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                                        ) {
                                            Text(
                                                text = title,
                                                style = MaterialTheme.typography.bodyMedium,
                                                fontWeight = FontWeight.SemiBold,
                                                maxLines = 1,
                                                overflow = TextOverflow.Ellipsis,
                                            )
                                            Text(
                                                text = statusTag,
                                                style = MaterialTheme.typography.labelSmall,
                                                color = if (call.status == "failed") {
                                                    MaterialTheme.colorScheme.error
                                                } else {
                                                    MaterialTheme.colorScheme.primary
                                                },
                                            )
                                        }
                                        if (call.objective.isNotBlank()) {
                                            Text(
                                                text = call.objective,
                                                style = MaterialTheme.typography.bodySmall,
                                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                                maxLines = 1,
                                                overflow = TextOverflow.Ellipsis,
                                            )
                                        }
                                    }
                                    IconButton(
                                        onClick = {
                                            onSelectForRedial(call)
                                            expanded = false
                                        },
                                        modifier = Modifier.size(32.dp),
                                    ) {
                                        Icon(
                                            imageVector = Icons.Rounded.Replay,
                                            contentDescription = "带入重拨",
                                            tint = MaterialTheme.colorScheme.primary,
                                            modifier = Modifier.size(18.dp),
                                        )
                                    }
                                }
                                if (!call.callId.isNullOrBlank() &&
                                    (call.recordingStatus == "ready" || call.recordingStatus == "processing")
                                ) {
                                    PstnRecordingMiniPlayer(
                                        call = call,
                                        compact = true,
                                    )
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
