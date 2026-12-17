package com.agentreact.android.ui.settings

import android.content.ClipData
import android.content.ClipboardManager
import androidx.compose.foundation.background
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
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.Logout
import androidx.compose.material.icons.rounded.AdminPanelSettings
import androidx.compose.material.icons.rounded.Badge
import androidx.compose.material.icons.rounded.CheckCircleOutline
import androidx.compose.material.icons.rounded.Edit
import androidx.compose.material.icons.rounded.Email
import androidx.compose.material.icons.rounded.History
import androidx.compose.material.icons.rounded.Lock
import androidx.compose.material.icons.rounded.Person
import androidx.compose.material.icons.rounded.Visibility
import androidx.compose.material.icons.rounded.VisibilityOff
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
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
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.UserInfo
import com.agentreact.android.ui.theme.FlFormSheet
import com.agentreact.android.ui.theme.FlTagPill
import com.agentreact.android.ui.theme.LocalAppFeedback
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter

private enum class ProfileSheetMode {
    NONE,
    EDIT_PROFILE,
    CHANGE_PASSWORD,
}

@Composable
internal fun SettingsProfileSubPage(
    prefs: AppPreferences,
    currentUser: UserInfo?,
    busy: Boolean,
    statusMessage: String?,
    errorMessage: String?,
    onClearStatusMessage: () -> Unit,
    onClearErrorMessage: () -> Unit,
    onUpdateProfile: (displayName: String, onSuccess: () -> Unit) -> Unit,
    onChangePassword: (oldPassword: String, newPassword: String, onSuccess: () -> Unit) -> Unit,
    onOpenLogoutDialog: () -> Unit,
) {
    val context = LocalContext.current
    val appFeedback = LocalAppFeedback.current
    var activeSheet by remember { mutableStateOf(ProfileSheetMode.NONE) }

    LaunchedEffect(statusMessage, appFeedback) {
        val msg = statusMessage?.trim()
        if (!msg.isNullOrEmpty() && appFeedback != null) {
            appFeedback.showSuccess(msg)
            onClearStatusMessage()
        }
    }
    LaunchedEffect(errorMessage, appFeedback) {
        val err = errorMessage?.trim()
        if (!err.isNullOrEmpty() && appFeedback != null) {
            appFeedback.showError(err)
            onClearErrorMessage()
        }
    }

    val resolvedUsername = currentUser?.username?.takeIf { it.isNotBlank() }
        ?: prefs.username.ifBlank { "未命名用户" }
    val avatarInitial = remember(resolvedUsername) {
        resolvedUsername.trim().firstOrNull()?.uppercaseChar()?.toString() ?: "?"
    }
    val isAdmin = currentUser?.isAdmin == true
    val roleLabel = if (isAdmin) "超级管理员" else "普通用户"
    val emailText = currentUser?.email?.trim().orEmpty()
    val accountIdText = currentUser?.id?.takeIf { it > 0 }?.let { "#$it" } ?: "--"
    val createdAtText = remember(currentUser?.createdAt) {
        formatProfileDateTime(currentUser?.createdAt.orEmpty())
    }
    val statusText = when {
        currentUser == null -> "在线 · 已登录"
        currentUser.isActive -> "正常 · 当前在线"
        else -> "已停用"
    }

    fun copyToClipboard(label: String, value: String, toastMessage: String) {
        if (value.isBlank() || value == "--") return
        val clipboard = context.getSystemService(ClipboardManager::class.java)
        clipboard?.setPrimaryClip(ClipData.newPlainText(label, value))
        appFeedback?.showSuccess(toastMessage)
    }

    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 10.dp, bottom = 36.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        // 个人资料摘要名片
        item {
            SettingsGroupCard {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 16.dp, vertical = 18.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Box(
                        modifier = Modifier
                            .size(56.dp)
                            .clip(CircleShape)
                            .background(MaterialTheme.colorScheme.primaryContainer),
                        contentAlignment = Alignment.Center,
                    ) {
                        Text(
                            text = avatarInitial,
                            style = MaterialTheme.typography.headlineSmall,
                            fontWeight = FontWeight.Bold,
                            color = MaterialTheme.colorScheme.onPrimaryContainer,
                        )
                    }
                    Spacer(modifier = Modifier.width(14.dp))
                    Column(
                        modifier = Modifier.weight(1f),
                        verticalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            Text(
                                text = resolvedUsername,
                                style = MaterialTheme.typography.titleMedium,
                                fontWeight = FontWeight.Bold,
                                color = MaterialTheme.colorScheme.onSurface,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.weight(1f, fill = false),
                            )
                            FlTagPill(text = roleLabel, highlight = isAdmin)
                        }
                        Text(
                            text = emailText.ifBlank { "未绑定邮箱" },
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                    Spacer(modifier = Modifier.width(8.dp))
                    FilledTonalButton(
                        onClick = { activeSheet = ProfileSheetMode.EDIT_PROFILE },
                        shape = CircleShape,
                        contentPadding = PaddingValues(horizontal = 14.dp, vertical = 6.dp),
                        modifier = Modifier.height(34.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Edit,
                            contentDescription = null,
                            modifier = Modifier.size(15.dp),
                        )
                        Spacer(modifier = Modifier.width(4.dp))
                        Text(
                            text = "编辑",
                            style = MaterialTheme.typography.labelMedium,
                            fontWeight = FontWeight.SemiBold,
                        )
                    }
                }
            }
        }

        // 基本信息
        item {
            SettingsGroupSection(label = "基本信息") {
                SettingsListRow(
                    icon = Icons.Rounded.Person,
                    title = "用户名",
                    trailingText = resolvedUsername,
                    onClick = { activeSheet = ProfileSheetMode.EDIT_PROFILE },
                )
                SettingsRowDivider()
                SettingsListRow(
                    icon = Icons.Rounded.Email,
                    title = "绑定邮箱",
                    trailingText = emailText.ifBlank { "未绑定" },
                    monoTrailing = emailText.isNotBlank(),
                    showChevron = false,
                    onClick = {
                        if (emailText.isNotBlank()) {
                            copyToClipboard("email", emailText, "已复制邮箱地址")
                        }
                    },
                )
                SettingsRowDivider()
                SettingsListRow(
                    icon = Icons.Rounded.Badge,
                    title = "账号编号",
                    trailingText = accountIdText,
                    monoTrailing = true,
                    showChevron = false,
                    onClick = {
                        if (accountIdText != "--") {
                            copyToClipboard("account_id", accountIdText, "已复制账号编号")
                        }
                    },
                )
                SettingsRowDivider()
                SettingsListRow(
                    icon = Icons.Rounded.AdminPanelSettings,
                    title = "账号角色",
                    trailingText = roleLabel,
                    showChevron = false,
                    onClick = {},
                )
                SettingsRowDivider()
                SettingsListRow(
                    icon = Icons.Rounded.History,
                    title = "注册时间",
                    trailingText = createdAtText,
                    monoTrailing = createdAtText != "--",
                    showChevron = false,
                    onClick = {},
                )
            }
        }

        // 账号与安全
        item {
            SettingsGroupSection(label = "账号与安全") {
                SettingsListRow(
                    icon = Icons.Rounded.Lock,
                    title = "修改登录密码",
                    trailingText = "修改",
                    onClick = { activeSheet = ProfileSheetMode.CHANGE_PASSWORD },
                )
                SettingsRowDivider()
                SettingsListRow(
                    icon = Icons.Rounded.CheckCircleOutline,
                    title = "账号状态",
                    trailingText = statusText,
                    showChevron = false,
                    onClick = {},
                )
            }
        }

        // 退出当前账号
        item {
            SettingsGroupCard {
                SettingsListRow(
                    icon = Icons.AutoMirrored.Rounded.Logout,
                    title = "退出登录",
                    showChevron = false,
                    tint = MaterialTheme.colorScheme.error,
                    onClick = onOpenLogoutDialog,
                )
            }
        }
    }

    when (activeSheet) {
        ProfileSheetMode.EDIT_PROFILE -> EditProfileSheet(
            currentUsername = resolvedUsername,
            busy = busy,
            onDismiss = { activeSheet = ProfileSheetMode.NONE },
            onSubmit = { nextName ->
                onUpdateProfile(nextName) {
                    activeSheet = ProfileSheetMode.NONE
                }
            },
        )

        ProfileSheetMode.CHANGE_PASSWORD -> ChangePasswordSheet(
            busy = busy,
            onDismiss = { activeSheet = ProfileSheetMode.NONE },
            onSubmit = { oldPwd, newPwd ->
                onChangePassword(oldPwd, newPwd) {
                    activeSheet = ProfileSheetMode.NONE
                }
            },
        )

        ProfileSheetMode.NONE -> Unit
    }
}

@Composable
private fun EditProfileSheet(
    currentUsername: String,
    busy: Boolean,
    onDismiss: () -> Unit,
    onSubmit: (String) -> Unit,
) {
    var draftName by remember(currentUsername) { mutableStateOf(currentUsername) }
    val trimmed = draftName.trim()
    val hasChanges = trimmed != currentUsername.trim()
    val invalidLength = trimmed.isNotEmpty() && trimmed.length < 2
    val canSave = trimmed.length >= 2 && hasChanges

    FlFormSheet(
        title = "编辑个人资料",
        subtitle = "修改在工作台与会话中显示的用户名",
        icon = Icons.Rounded.Person,
        confirmLabel = "保存修改",
        confirmEnabled = canSave,
        busy = busy,
        hasUnsavedChanges = hasChanges,
        onDismiss = onDismiss,
        onConfirm = { onSubmit(trimmed) },
    ) {
        OutlinedTextField(
            value = draftName,
            onValueChange = { if (it.length <= 64) draftName = it },
            singleLine = true,
            shape = RoundedCornerShape(14.dp),
            label = { Text("用户名") },
            placeholder = { Text("输入新的用户名（至少 2 个字符）") },
            isError = invalidLength,
            supportingText = if (invalidLength) {
                { Text("用户名长度至少为 2 个字符") }
            } else {
                null
            },
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
            modifier = Modifier.fillMaxWidth(),
        )
    }
}

@Composable
private fun ChangePasswordSheet(
    busy: Boolean,
    onDismiss: () -> Unit,
    onSubmit: (oldPassword: String, newPassword: String) -> Unit,
) {
    var oldPassword by remember { mutableStateOf("") }
    var newPassword by remember { mutableStateOf("") }
    var confirmPassword by remember { mutableStateOf("") }
    var showOld by remember { mutableStateOf(false) }
    var showNew by remember { mutableStateOf(false) }
    var showConfirm by remember { mutableStateOf(false) }

    val hasAnyInput = oldPassword.isNotEmpty() || newPassword.isNotEmpty() || confirmPassword.isNotEmpty()
    val newTooShort = newPassword.isNotEmpty() && newPassword.length < 8
    val mismatch = confirmPassword.isNotEmpty() && confirmPassword != newPassword
    val canSave = oldPassword.isNotEmpty() && newPassword.length >= 8 && confirmPassword == newPassword

    FlFormSheet(
        title = "修改登录密码",
        subtitle = "新密码至少 8 位，修改成功后将自动退出当前登录态",
        icon = Icons.Rounded.Lock,
        confirmLabel = "确认修改",
        confirmEnabled = canSave,
        busy = busy,
        hasUnsavedChanges = hasAnyInput,
        onDismiss = onDismiss,
        onConfirm = { onSubmit(oldPassword, newPassword) },
    ) {
        ProfilePasswordField(
            value = oldPassword,
            onValueChange = { oldPassword = it },
            label = "当前密码",
            placeholder = "输入当前登录密码",
            visible = showOld,
            onToggleVisible = { showOld = !showOld },
            imeAction = ImeAction.Next,
        )
        ProfilePasswordField(
            value = newPassword,
            onValueChange = { newPassword = it },
            label = "新密码",
            placeholder = "至少 8 位字符",
            visible = showNew,
            onToggleVisible = { showNew = !showNew },
            isError = newTooShort,
            supportingText = if (newTooShort) "新密码长度至少为 8 位" else null,
            imeAction = ImeAction.Next,
        )
        ProfilePasswordField(
            value = confirmPassword,
            onValueChange = { confirmPassword = it },
            label = "确认新密码",
            placeholder = "再次输入新密码",
            visible = showConfirm,
            onToggleVisible = { showConfirm = !showConfirm },
            isError = mismatch,
            supportingText = if (mismatch) "两次输入的新密码不一致" else null,
            imeAction = ImeAction.Done,
        )
    }
}

@Composable
private fun ProfilePasswordField(
    value: String,
    onValueChange: (String) -> Unit,
    label: String,
    placeholder: String,
    visible: Boolean,
    onToggleVisible: () -> Unit,
    isError: Boolean = false,
    supportingText: String? = null,
    imeAction: ImeAction = ImeAction.Next,
) {
    OutlinedTextField(
        value = value,
        onValueChange = onValueChange,
        singleLine = true,
        shape = RoundedCornerShape(14.dp),
        label = { Text(label) },
        placeholder = { Text(placeholder) },
        isError = isError,
        supportingText = supportingText?.let { msg -> { Text(msg) } },
        visualTransformation = if (visible) VisualTransformation.None else PasswordVisualTransformation(),
        trailingIcon = {
            IconButton(onClick = onToggleVisible) {
                Icon(
                    imageVector = if (visible) Icons.Rounded.VisibilityOff else Icons.Rounded.Visibility,
                    contentDescription = if (visible) "隐藏密码" else "显示密码",
                )
            }
        },
        keyboardOptions = KeyboardOptions(imeAction = imeAction),
        modifier = Modifier.fillMaxWidth(),
    )
}

private val PROFILE_DATE_FORMATTER: DateTimeFormatter =
    DateTimeFormatter.ofPattern("yyyy-MM-dd HH:mm")

private fun formatProfileDateTime(raw: String): String {
    val trimmed = raw.trim()
    if (trimmed.isEmpty()) return "--"
    return runCatching {
        Instant.parse(trimmed)
            .atZone(ZoneId.systemDefault())
            .format(PROFILE_DATE_FORMATTER)
    }.getOrElse {
        if (trimmed.length >= 10) trimmed.take(10) else trimmed
    }
}
