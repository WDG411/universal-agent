package com.agentreact.android.ui.voice

import android.Manifest
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.ContactPhone
import androidx.compose.material.icons.rounded.Contacts
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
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
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentreact.android.core.contacts.DeviceContactItem
import com.agentreact.android.core.contacts.DeviceContactsRepository
import com.agentreact.android.core.network.PstnContact
import com.agentreact.android.core.network.PstnPersona
import com.agentreact.android.ui.theme.FlInnerShape
import com.agentreact.android.ui.theme.FlPillShape
import com.agentreact.android.ui.theme.FlResizableLazyBox
import com.agentreact.android.ui.theme.FlTagPill
import com.agentreact.android.ui.theme.FlTonalCard

/**
 * 统一通讯录选号面板：
 * - 优先展示用户在软件「代打电话管理 -> 常用通讯录」中添加的联系人（无需系统权限即可直接选号，
 *   并展示关系标签、专属备注与绑定分身；选中后自动联动切换偏好分身）；
 * - 下方融合手机系统通讯录（按标准化号码自动去重；未授权时提供一键授权入口，不阻断常用通讯录）。
 */
@Composable
internal fun PstnContactsPickerCard(
    savedContacts: List<PstnContact>,
    personas: List<PstnPersona>,
    contactsRepository: DeviceContactsRepository,
    onSelectSavedContact: (PstnContact) -> Unit,
    onSelectDeviceContact: (DeviceContactItem) -> Unit,
    onClose: () -> Unit,
) {
    var searchQuery by remember { mutableStateOf("") }
    var contactsGranted by remember { mutableStateOf(contactsRepository.hasContactsPermission()) }
    var deviceContacts by remember { mutableStateOf<List<DeviceContactItem>>(emptyList()) }

    val contactsPermissionLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.RequestPermission(),
    ) { granted ->
        contactsGranted = granted
    }

    LaunchedEffect(contactsGranted, searchQuery) {
        deviceContacts = if (contactsGranted) {
            contactsRepository.searchContacts(searchQuery, limit = 30)
        } else {
            emptyList()
        }
    }

    val personaNameMap = remember(personas) {
        personas.mapNotNull { p -> p.id?.let { it to p.name.ifBlank { "默认分身" } } }.toMap()
    }

    val trimmedQuery = searchQuery.trim().lowercase()
    val digitsQuery = trimmedQuery.filter { it.isDigit() }

    val filteredSaved = remember(savedContacts, trimmedQuery, digitsQuery) {
        if (trimmedQuery.isEmpty()) {
            savedContacts
        } else {
            savedContacts.filter { c ->
                c.displayName.lowercase().contains(trimmedQuery) ||
                    c.nickname.lowercase().contains(trimmedQuery) ||
                    c.relationship.lowercase().contains(trimmedQuery) ||
                    c.profileBackground.lowercase().contains(trimmedQuery) ||
                    c.communicationTips.lowercase().contains(trimmedQuery) ||
                    c.notes.lowercase().contains(trimmedQuery) ||
                    c.phoneNumber.lowercase().contains(trimmedQuery) ||
                    (digitsQuery.isNotEmpty() &&
                        DeviceContactsRepository.normalizePhoneForDial(c.phoneNumber).contains(digitsQuery))
            }
        }
    }

    val savedNormalizedPhones = remember(savedContacts) {
        savedContacts
            .map { DeviceContactsRepository.normalizePhoneForDial(it.phoneNumber) }
            .filter { it.isNotEmpty() }
            .toSet()
    }

    val dedupedDeviceContacts = remember(deviceContacts, savedNormalizedPhones) {
        deviceContacts.filter { item ->
            val norm = DeviceContactsRepository.normalizePhoneForDial(item.phoneNumber)
            norm.isEmpty() || norm !in savedNormalizedPhones
        }
    }

    FlTonalCard(modifier = Modifier.fillMaxWidth()) {
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(
                    imageVector = Icons.Rounded.Contacts,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.primary,
                    modifier = Modifier.size(18.dp),
                )
                Spacer(modifier = Modifier.width(6.dp))
                Text(
                    text = "选择联系人（常用通讯录 + 手机通讯录）",
                    style = MaterialTheme.typography.labelLarge,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                IconButton(
                    onClick = onClose,
                    modifier = Modifier.size(28.dp),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.Close,
                        contentDescription = "收起通讯录",
                        modifier = Modifier.size(16.dp),
                    )
                }
            }

            OutlinedTextField(
                value = searchQuery,
                onValueChange = { searchQuery = it },
                placeholder = { Text("搜索姓名、称呼、档案、备注或号码…") },
                leadingIcon = {
                    Icon(
                        imageVector = Icons.Rounded.Search,
                        contentDescription = null,
                        modifier = Modifier.size(18.dp),
                    )
                },
                singleLine = true,
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Text),
                shape = FlInnerShape,
                modifier = Modifier.fillMaxWidth(),
            )

            FlResizableLazyBox(
                minHeight = 140.dp,
                defaultHeight = 240.dp,
                maxHeight = 460.dp,
                showFrame = false,
                containerColor = MaterialTheme.colorScheme.surfaceContainerLow,
                contentPadding = PaddingValues(0.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                if (filteredSaved.isNotEmpty()) {
                    item(key = "hdr_saved") {
                        PickerSectionCaption("常用通讯录（${filteredSaved.size}）")
                    }
                    items(
                        items = filteredSaved,
                        key = { "saved_${it.id.ifBlank { it.phoneNumber }}" },
                    ) { contact ->
                        val preferredPersonaName = contact.preferredPersonaId?.let { personaNameMap[it] }
                        SavedContactRow(
                            contact = contact,
                            preferredPersonaName = preferredPersonaName,
                            onClick = { onSelectSavedContact(contact) },
                        )
                    }
                }

                item(key = "hdr_device") {
                    PickerSectionCaption(
                        if (contactsGranted) {
                            "手机通讯录（${dedupedDeviceContacts.size}）"
                        } else {
                            "手机通讯录"
                        },
                    )
                }

                if (!contactsGranted) {
                    item(key = "grant_device_contacts") {
                        Surface(
                            shape = FlInnerShape,
                            color = MaterialTheme.colorScheme.surfaceContainerLow,
                            border = BorderStroke(
                                1.dp,
                                MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f),
                            ),
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(horizontal = 12.dp, vertical = 9.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                Text(
                                    text = "授权读取手机通讯录（仅本地检索，不上传）",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    modifier = Modifier.weight(1f),
                                )
                                FilledTonalButton(
                                    onClick = {
                                        contactsPermissionLauncher.launch(Manifest.permission.READ_CONTACTS)
                                    },
                                    shape = FlPillShape,
                                    contentPadding = PaddingValues(horizontal = 12.dp, vertical = 4.dp),
                                    modifier = Modifier.height(32.dp),
                                ) {
                                    Text("去授权", style = MaterialTheme.typography.labelMedium)
                                }
                            }
                        }
                    }
                } else if (dedupedDeviceContacts.isEmpty()) {
                    item(key = "empty_device") {
                        Text(
                            text = if (filteredSaved.isEmpty()) {
                                "未找到匹配的联系人"
                            } else {
                                "手机通讯录中无更多匹配项"
                            },
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.padding(horizontal = 4.dp, vertical = 4.dp),
                        )
                    }
                } else {
                    items(
                        items = dedupedDeviceContacts,
                        key = { "device_${it.id}_${it.phoneNumber}" },
                    ) { item ->
                        DeviceContactRow(
                            item = item,
                            onClick = { onSelectDeviceContact(item) },
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun PickerSectionCaption(text: String) {
    Text(
        text = text,
        style = MaterialTheme.typography.labelSmall,
        fontWeight = FontWeight.SemiBold,
        color = MaterialTheme.colorScheme.primary,
        modifier = Modifier.padding(top = 2.dp, start = 2.dp),
    )
}

@Composable
private fun SavedContactRow(
    contact: PstnContact,
    preferredPersonaName: String?,
    onClick: () -> Unit,
) {
    Surface(
        shape = FlInnerShape,
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        border = BorderStroke(0.8.dp, MaterialTheme.colorScheme.primary.copy(alpha = 0.22f)),
        modifier = Modifier
            .fillMaxWidth()
            .clip(FlInnerShape)
            .clickable(onClick = onClick),
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 12.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(3.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Icon(
                    imageVector = Icons.Rounded.ContactPhone,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.primary,
                    modifier = Modifier.size(15.dp),
                )
                Text(
                    text = buildString {
                        append(contact.displayName.ifBlank { contact.phoneNumber })
                        if (contact.nickname.isNotBlank() && contact.nickname != contact.displayName) {
                            append("（${contact.nickname}）")
                        }
                    },
                    style = MaterialTheme.typography.bodyMedium,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                if (contact.relationship.isNotBlank()) {
                    FlTagPill(text = contact.relationship, highlight = true)
                }
                if (!preferredPersonaName.isNullOrBlank()) {
                    FlTagPill(text = preferredPersonaName, highlight = false)
                }
            }
            val detailPreview = listOf(
                contact.profileBackground,
                contact.communicationTips,
                contact.notes,
            ).firstOrNull { it.isNotBlank() }.orEmpty()
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Text(
                    text = contact.phoneNumber,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                if (detailPreview.isNotBlank()) {
                    Text(
                        text = "· $detailPreview",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f),
                    )
                }
            }
        }
    }
}

@Composable
private fun DeviceContactRow(
    item: DeviceContactItem,
    onClick: () -> Unit,
) {
    Surface(
        shape = FlInnerShape,
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        modifier = Modifier
            .fillMaxWidth()
            .clip(FlInnerShape)
            .clickable(onClick = onClick),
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
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
            Spacer(modifier = Modifier.width(8.dp))
            Text(
                text = item.phoneNumber,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}
