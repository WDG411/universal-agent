package com.agentreact.android.ui.console

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Visibility
import androidx.compose.material.icons.rounded.VisibilityOff
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Checkbox
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.dp
import com.agentreact.android.core.network.ConsolePermissionItem
import com.agentreact.android.core.network.ConsoleRoleItem
import com.agentreact.android.core.network.ConsoleUserItem
import com.agentreact.android.core.network.MailAccountItem

private val ROLE_CODE_REGEX = Regex("^[a-z][a-z0-9_-]{1,39}$")

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun EditUserDialog(
    user: ConsoleUserItem,
    currentUserId: Int?,
    availableRoles: List<ConsoleRoleItem>,
    onDismiss: () -> Unit,
    onSave: (userId: Int, username: String, email: String, roleCode: String, status: String, password: String?) -> Unit,
) {
    val initialRole = remember(user) {
        user.role.ifBlank { user.roles.firstOrNull().orEmpty() }.ifBlank { "user" }
    }
    val initialPassword = remember(user.id, user.password) { user.password.orEmpty() }
    var username by remember(user.id) { mutableStateOf(user.username) }
    var email by remember(user.id) { mutableStateOf(user.email) }
    var roleCode by remember(user.id) { mutableStateOf(initialRole) }
    var active by remember(user.id) { mutableStateOf(user.status == "active") }
    var password by remember(user.id, initialPassword) { mutableStateOf(initialPassword) }
    var showPassword by remember(user.id) { mutableStateOf(false) }

    val roleOptions = remember(availableRoles, initialRole) {
        val base = availableRoles.map { it.code to it.name }.toMutableList()
        if (base.none { it.first == initialRole }) {
            base.add(0, initialRole to initialRole)
        }
        base
    }
    val isSelf = user.id == currentUserId
    val passwordDirty = password != initialPassword
    val trimmedPwd = password.trim()
    val pwdInvalid = passwordDirty && trimmedPwd.isNotEmpty() && trimmedPwd.length < 6
    val canSave = username.trim().length >= 2 &&
        email.trim().length >= 5 &&
        roleCode.trim().length >= 2 &&
        !pwdInvalid

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("编辑用户 · ${user.username}") },
        text = {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(max = 460.dp)
                    .verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                OutlinedTextField(
                    value = username,
                    onValueChange = { username = it },
                    singleLine = true,
                    label = { Text("用户名") },
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = email,
                    onValueChange = { email = it },
                    singleLine = true,
                    label = { Text("邮箱") },
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Email),
                    modifier = Modifier.fillMaxWidth(),
                )
                Text(
                    text = "角色",
                    style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                if (roleOptions.size > 1) {
                    FlowRow(
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        roleOptions.forEach { (code, label) ->
                            FilterChip(
                                selected = roleCode == code,
                                onClick = { roleCode = code },
                                label = { Text(if (label == code) code else "$label ($code)") },
                            )
                        }
                    }
                } else {
                    OutlinedTextField(
                        value = roleCode,
                        onValueChange = { roleCode = it },
                        singleLine = true,
                        label = { Text("角色标识") },
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
                OutlinedTextField(
                    value = password,
                    onValueChange = { password = it },
                    singleLine = true,
                    label = { Text("登录密码") },
                    placeholder = { Text(if (initialPassword.isNotEmpty()) "点击右侧眼睛查看原密码，直接修改可重置" else "输入新密码（至少 6 位）") },
                    isError = pwdInvalid,
                    supportingText = if (pwdInvalid) {
                        { Text("新密码至少 6 位") }
                    } else null,
                    visualTransformation = if (showPassword) VisualTransformation.None else PasswordVisualTransformation(),
                    trailingIcon = {
                        IconButton(onClick = { showPassword = !showPassword }) {
                            Icon(
                                imageVector = if (showPassword) Icons.Rounded.VisibilityOff else Icons.Rounded.Visibility,
                                contentDescription = if (showPassword) "隐藏密码" else "显示密码",
                            )
                        }
                    },
                    modifier = Modifier.fillMaxWidth(),
                )
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    Column(modifier = Modifier.weight(1f)) {
                        Text("账号启用", style = MaterialTheme.typography.bodyMedium)
                        if (isSelf) {
                            Text(
                                text = "当前登录账号不可禁用",
                                style = MaterialTheme.typography.labelSmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    }
                    Switch(
                        checked = active,
                        enabled = !isSelf,
                        onCheckedChange = { active = it },
                    )
                }
            }
        },
        confirmButton = {
            TextButton(
                enabled = canSave,
                onClick = {
                    onSave(
                        user.id,
                        username,
                        email,
                        roleCode,
                        if (active) "active" else "disabled",
                        if (passwordDirty) trimmedPwd.ifEmpty { null } else null,
                    )
                },
            ) { Text("保存") }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("取消") } },
    )
}

@Composable
internal fun RoleEditorDialog(
    editing: ConsoleRoleItem?,
    availablePermissions: List<ConsolePermissionItem>,
    onDismiss: () -> Unit,
    onSave: (editing: ConsoleRoleItem?, code: String, name: String, description: String, permissions: List<String>) -> Unit,
) {
    var code by remember(editing?.code) { mutableStateOf(editing?.code.orEmpty()) }
    var name by remember(editing?.code) { mutableStateOf(editing?.name.orEmpty()) }
    var description by remember(editing?.code) { mutableStateOf(editing?.description.orEmpty()) }
    var selectedPerms by remember(editing?.code) { mutableStateOf(editing?.permissions?.toSet() ?: emptySet()) }

    val groupedPermissions = remember(availablePermissions) {
        availablePermissions.groupBy { it.group.ifBlank { "其他权限" } }
    }
    val trimmedCode = code.trim()
    val codeInvalid = editing == null && trimmedCode.isNotEmpty() && !ROLE_CODE_REGEX.matches(trimmedCode)
    val canSave = name.trim().isNotEmpty() &&
        (editing != null || ROLE_CODE_REGEX.matches(trimmedCode))

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(if (editing == null) "新建角色" else "编辑角色 · ${editing.name}") },
        text = {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(max = 480.dp)
                    .verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                OutlinedTextField(
                    value = code,
                    onValueChange = { if (editing == null) code = it.lowercase() },
                    enabled = editing == null,
                    singleLine = true,
                    label = { Text("角色标识（code）") },
                    placeholder = { Text("例如 auditor、ops_viewer") },
                    isError = codeInvalid,
                    supportingText = if (codeInvalid) {
                        { Text("需以小写字母开头，2–40 位小写字母/数字/_/-") }
                    } else null,
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = name,
                    onValueChange = { name = it },
                    singleLine = true,
                    label = { Text("角色名称") },
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = description,
                    onValueChange = { description = it },
                    minLines = 2,
                    maxLines = 3,
                    label = { Text("角色描述") },
                    modifier = Modifier.fillMaxWidth(),
                )
                HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f))
                Text(
                    text = "权限配置（已选 ${selectedPerms.size} 项）",
                    style = MaterialTheme.typography.titleSmall,
                    fontWeight = FontWeight.SemiBold,
                )
                if (groupedPermissions.isEmpty()) {
                    Text(
                        text = "正在加载权限清单或暂无可配置权限点",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                } else {
                    groupedPermissions.forEach { (group, items) ->
                        Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                            Text(
                                text = group,
                                style = MaterialTheme.typography.labelMedium,
                                color = MaterialTheme.colorScheme.primary,
                                fontWeight = FontWeight.SemiBold,
                                modifier = Modifier.padding(top = 4.dp),
                            )
                            items.forEach { perm ->
                                val checked = perm.code in selectedPerms
                                Row(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .clickable {
                                            selectedPerms = if (checked) {
                                                selectedPerms - perm.code
                                            } else {
                                                selectedPerms + perm.code
                                            }
                                        }
                                        .padding(vertical = 2.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Checkbox(
                                        checked = checked,
                                        onCheckedChange = { isChecked ->
                                            selectedPerms = if (isChecked) {
                                                selectedPerms + perm.code
                                            } else {
                                                selectedPerms - perm.code
                                            }
                                        },
                                    )
                                    Column(modifier = Modifier.weight(1f)) {
                                        Text(
                                            text = perm.description.ifBlank { perm.code },
                                            style = MaterialTheme.typography.bodySmall,
                                        )
                                        Text(
                                            text = perm.code,
                                            style = MaterialTheme.typography.labelSmall,
                                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
            }
        },
        confirmButton = {
            TextButton(
                enabled = canSave,
                onClick = { onSave(editing, trimmedCode, name, description, selectedPerms.sorted()) },
            ) { Text("保存") }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("取消") } },
    )
}

@Composable
internal fun MailAccountEditorDialog(
    editing: MailAccountItem?,
    onDismiss: () -> Unit,
    onSave: (
        editing: MailAccountItem?,
        name: String,
        smtpHost: String,
        smtpPort: Int,
        useTls: Boolean,
        username: String,
        password: String?,
        fromEmail: String,
        fromName: String,
        enabled: Boolean,
        priority: Int,
    ) -> Unit,
) {
    val initialPassword = remember(editing?.id, editing?.password) { editing?.password.orEmpty() }
    var name by remember(editing?.id) { mutableStateOf(editing?.name.orEmpty()) }
    var smtpHost by remember(editing?.id) { mutableStateOf(editing?.smtpHost.orEmpty()) }
    var smtpPortText by remember(editing?.id) { mutableStateOf((editing?.smtpPort ?: 465).toString()) }
    var useTls by remember(editing?.id) { mutableStateOf(editing?.useTls ?: true) }
    var username by remember(editing?.id) { mutableStateOf(editing?.username.orEmpty()) }
    var password by remember(editing?.id, initialPassword) { mutableStateOf(initialPassword) }
    var showPassword by remember(editing?.id) { mutableStateOf(false) }
    var fromEmail by remember(editing?.id) { mutableStateOf(editing?.fromEmail.orEmpty()) }
    var fromName by remember(editing?.id) { mutableStateOf(editing?.fromName?.ifBlank { "Universal Agent" } ?: "Universal Agent") }
    var priorityText by remember(editing?.id) { mutableStateOf((editing?.priority ?: 100).toString()) }
    var enabled by remember(editing?.id) { mutableStateOf(editing?.enabled ?: true) }
    val passwordDirty = editing == null || password != initialPassword

    val parsedPort = smtpPortText.trim().toIntOrNull()
    val parsedPriority = priorityText.trim().toIntOrNull()
    val canSave = name.trim().isNotEmpty() &&
        smtpHost.trim().isNotEmpty() &&
        parsedPort != null && parsedPort in 1..65535 &&
        username.trim().isNotEmpty() &&
        fromEmail.trim().length >= 5 &&
        parsedPriority != null && parsedPriority in 0..10000 &&
        (editing != null || password.trim().isNotEmpty())

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(if (editing == null) "新增发信邮箱" else "编辑发信邮箱 · ${editing.name}") },
        text = {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(max = 480.dp)
                    .verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                OutlinedTextField(
                    value = name,
                    onValueChange = { name = it },
                    singleLine = true,
                    label = { Text("配置名称") },
                    modifier = Modifier.fillMaxWidth(),
                )
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedTextField(
                        value = smtpHost,
                        onValueChange = { smtpHost = it },
                        singleLine = true,
                        label = { Text("SMTP 主机") },
                        modifier = Modifier.weight(1.8f),
                    )
                    OutlinedTextField(
                        value = smtpPortText,
                        onValueChange = { smtpPortText = it.filter(Char::isDigit) },
                        singleLine = true,
                        label = { Text("端口") },
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                        modifier = Modifier.weight(1f),
                    )
                }
                OutlinedTextField(
                    value = username,
                    onValueChange = { username = it },
                    singleLine = true,
                    label = { Text("SMTP 用户名") },
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = password,
                    onValueChange = { password = it },
                    singleLine = true,
                    label = { Text("SMTP 密码 / 授权码") },
                    placeholder = { Text(if (editing == null) "必填" else "点击右侧眼睛查看已保存密码") },
                    visualTransformation = if (showPassword) VisualTransformation.None else PasswordVisualTransformation(),
                    trailingIcon = {
                        IconButton(onClick = { showPassword = !showPassword }) {
                            Icon(
                                imageVector = if (showPassword) Icons.Rounded.VisibilityOff else Icons.Rounded.Visibility,
                                contentDescription = if (showPassword) "隐藏密码" else "显示密码",
                            )
                        }
                    },
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = fromEmail,
                    onValueChange = { fromEmail = it },
                    singleLine = true,
                    label = { Text("发件邮箱") },
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Email),
                    modifier = Modifier.fillMaxWidth(),
                )
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedTextField(
                        value = fromName,
                        onValueChange = { fromName = it },
                        singleLine = true,
                        label = { Text("发件人名称") },
                        modifier = Modifier.weight(1.7f),
                    )
                    OutlinedTextField(
                        value = priorityText,
                        onValueChange = { priorityText = it.filter(Char::isDigit) },
                        singleLine = true,
                        label = { Text("优先级") },
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                        modifier = Modifier.weight(1f),
                    )
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    Text("启用 TLS / SSL", style = MaterialTheme.typography.bodyMedium)
                    Switch(checked = useTls, onCheckedChange = { useTls = it })
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    Text("启用该发信账号", style = MaterialTheme.typography.bodyMedium)
                    Switch(checked = enabled, onCheckedChange = { enabled = it })
                }
            }
        },
        confirmButton = {
            TextButton(
                enabled = canSave,
                onClick = {
                    onSave(
                        editing,
                        name,
                        smtpHost,
                        parsedPort ?: 465,
                        useTls,
                        username,
                        if (passwordDirty) password.trim().ifEmpty { null } else null,
                        fromEmail,
                        fromName,
                        enabled,
                        parsedPriority ?: 100,
                    )
                },
            ) { Text("保存") }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("取消") } },
    )
}
