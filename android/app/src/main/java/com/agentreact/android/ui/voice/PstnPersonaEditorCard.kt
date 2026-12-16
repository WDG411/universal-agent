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
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.ExpandLess
import androidx.compose.material.icons.rounded.ExpandMore
import androidx.compose.material.icons.rounded.Person
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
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
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentreact.android.core.network.PstnPersona
import com.agentreact.android.ui.theme.FlInnerShape
import com.agentreact.android.ui.theme.FlPillShape

private val STYLE_PRESETS = listOf(
    "随和简洁",
    "礼貌客气",
    "干脆直接",
    "熟人自然",
)

@Composable
internal fun PstnPersonaEditorCard(
    persona: PstnPersona,
    isLoading: Boolean,
    isSaving: Boolean,
    statusMessage: String?,
    onSave: (selfName: String, speakingStyle: String, background: String) -> Unit,
) {
    var expanded by remember { mutableStateOf(false) }
    var selfName by remember(persona.selfName, persona.updatedAt) { mutableStateOf(persona.selfName) }
    var speakingStyle by remember(persona.speakingStyle, persona.updatedAt) {
        mutableStateOf(persona.speakingStyle)
    }
    var background by remember(persona.background, persona.updatedAt) {
        mutableStateOf(persona.background)
    }

    val isDirty = selfName.trim() != persona.selfName.trim() ||
        speakingStyle.trim() != persona.speakingStyle.trim() ||
        background.trim() != persona.background.trim()

    val summaryText = buildString {
        val parts = mutableListOf<String>()
        if (persona.selfName.isNotBlank()) parts += persona.selfName.trim()
        if (persona.speakingStyle.isNotBlank()) parts += persona.speakingStyle.trim()
        if (parts.isEmpty() && persona.background.isBlank()) {
            append("未填写 · 点击设定自称、说话风格与常用背景")
        } else if (parts.isEmpty()) {
            append("已填个人背景 · 点击查看或修改")
        } else {
            append(parts.joinToString(" · "))
            if (persona.background.isNotBlank()) append(" · 已填背景")
        }
    }

    Surface(
        shape = FlInnerShape,
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.6f)),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(modifier = Modifier.fillMaxWidth()) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(FlInnerShape)
                    .clickable { expanded = !expanded }
                    .padding(horizontal = 12.dp, vertical = 10.dp),
            ) {
                Icon(
                    imageVector = Icons.Rounded.Person,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.primary,
                    modifier = Modifier.size(18.dp),
                )
                Spacer(modifier = Modifier.width(8.dp))
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = "本人分身档案（第一人称人设）",
                        style = MaterialTheme.typography.labelLarge,
                        fontWeight = FontWeight.SemiBold,
                    )
                    Text(
                        text = if (isLoading) "正在加载分身档案…" else summaryText,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                Icon(
                    imageVector = if (expanded) Icons.Rounded.ExpandLess else Icons.Rounded.ExpandMore,
                    contentDescription = if (expanded) "收起" else "展开",
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }

            AnimatedVisibility(visible = expanded) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(start = 12.dp, end = 12.dp, bottom = 12.dp),
                    verticalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    OutlinedTextField(
                        value = selfName,
                        onValueChange = { selfName = it },
                        label = { Text("我的自称") },
                        placeholder = { Text("例如：王先生 / 小王") },
                        singleLine = true,
                        shape = FlInnerShape,
                        modifier = Modifier.fillMaxWidth(),
                    )

                    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        Text(
                            text = "说话风格（点击快选或自定义）",
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .horizontalScroll(rememberScrollState()),
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            STYLE_PRESETS.forEach { preset ->
                                val selected = speakingStyle.trim() == preset
                                FilterChip(
                                    selected = selected,
                                    onClick = { speakingStyle = preset },
                                    label = { Text(preset, style = MaterialTheme.typography.labelSmall) },
                                )
                            }
                        }
                        OutlinedTextField(
                            value = speakingStyle,
                            onValueChange = { speakingStyle = it },
                            placeholder = { Text("例如：随和简洁，习惯说“行、好的、麻烦了”") },
                            singleLine = true,
                            shape = FlInnerShape,
                            modifier = Modifier.fillMaxWidth(),
                        )
                    }

                    OutlinedTextField(
                        value = background,
                        onValueChange = { background = it },
                        label = { Text("个人背景与常用信息") },
                        placeholder = { Text("例如：住润园3栋2单元，工作日白天上班，快递默认放门口别按门铃") },
                        minLines = 2,
                        maxLines = 5,
                        shape = FlInnerShape,
                        modifier = Modifier.fillMaxWidth(),
                    )

                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        if (!statusMessage.isNullOrBlank()) {
                            Text(
                                text = statusMessage,
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.primary,
                                modifier = Modifier.weight(1f),
                            )
                        } else {
                            Spacer(modifier = Modifier.weight(1f))
                        }
                        Button(
                            onClick = { onSave(selfName, speakingStyle, background) },
                            enabled = !isSaving && isDirty,
                            shape = FlPillShape,
                        ) {
                            if (isSaving) {
                                CircularProgressIndicator(
                                    modifier = Modifier.size(14.dp),
                                    strokeWidth = 2.dp,
                                    color = MaterialTheme.colorScheme.onPrimary,
                                )
                            } else {
                                Icon(
                                    imageVector = Icons.Rounded.Check,
                                    contentDescription = null,
                                    modifier = Modifier.size(16.dp),
                                )
                            }
                            Spacer(modifier = Modifier.width(6.dp))
                            Text(if (isSaving) "保存中…" else "保存分身档案")
                        }
                    }
                    Spacer(modifier = Modifier.height(2.dp))
                }
            }
        }
    }
}
