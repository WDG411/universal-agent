package com.agentreact.android.ui.auth

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.tween
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.BorderStroke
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
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Badge
import androidx.compose.material.icons.rounded.CheckCircleOutline
import androidx.compose.material.icons.rounded.Cloud
import androidx.compose.material.icons.rounded.Email
import androidx.compose.material.icons.rounded.ErrorOutline
import androidx.compose.material.icons.rounded.ExpandLess
import androidx.compose.material.icons.rounded.ExpandMore
import androidx.compose.material.icons.rounded.Key
import androidx.compose.material.icons.rounded.Lock
import androidx.compose.material.icons.rounded.Person
import androidx.compose.material.icons.rounded.Visibility
import androidx.compose.material.icons.rounded.VisibilityOff
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusDirection
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentreact.android.BuildConfig
import com.agentreact.android.ui.theme.AppMonoTypography
import com.agentreact.android.ui.theme.AppMotion
import com.agentreact.android.ui.theme.BrandRhinoIcon
import com.agentreact.android.ui.theme.FlDockShape
import com.agentreact.android.ui.theme.FlInnerShape
import com.agentreact.android.ui.theme.LocalOnToggleTheme
import com.agentreact.android.ui.theme.LocalSemanticColors
import com.agentreact.android.ui.theme.SegmentedPillTabs
import com.agentreact.android.ui.theme.ThemeToggleButton
import kotlinx.coroutines.delay

private enum class AuthTabMode(val label: String) {
    LOGIN("账号登录"),
    REGISTER("创建账号"),
}

@Composable
fun LoginScreen(
    initialServerUrl: String,
    initialUsername: String,
    isLoading: Boolean,
    errorMessage: String?,
    onLogin: (serverUrl: String, username: String, password: String) -> Unit,
    isSendingCode: Boolean = false,
    infoMessage: String? = null,
    onSendVerificationCode: (serverUrl: String, email: String, onSent: () -> Unit) -> Unit = { _, _, _ -> },
    onRegister: (
        serverUrl: String,
        username: String,
        displayName: String,
        email: String,
        password: String,
        verificationCode: String,
    ) -> Unit = { _, _, _, _, _, _ -> },
    onClearMessages: () -> Unit = {},
) {
    val onToggleTheme = LocalOnToggleTheme.current
    val semantics = LocalSemanticColors.current

    var mode by remember { mutableStateOf(AuthTabMode.LOGIN) }
    var serverUrl by remember(initialServerUrl) { mutableStateOf(initialServerUrl) }
    var username by remember(initialUsername) { mutableStateOf(initialUsername) }
    var displayName by remember { mutableStateOf("") }
    var email by remember { mutableStateOf("") }
    var verificationCode by remember { mutableStateOf("") }
    var password by remember { mutableStateOf("") }
    var confirmPassword by remember { mutableStateOf("") }
    var passwordVisible by remember { mutableStateOf(false) }
    var showServerEditor by remember { mutableStateOf(false) }
    var cooldownSeconds by remember { mutableIntStateOf(0) }
    var localPasswordError by remember { mutableStateOf<String?>(null) }
    val focusManager = LocalFocusManager.current

    LaunchedEffect(cooldownSeconds) {
        if (cooldownSeconds > 0) {
            delay(1000L)
            cooldownSeconds -= 1
        }
    }

    val canSubmitLogin = !isLoading && serverUrl.isNotBlank() && username.isNotBlank() && password.isNotBlank()
    val canSubmitRegister = !isLoading &&
        serverUrl.isNotBlank() &&
        username.isNotBlank() &&
        email.isNotBlank() &&
        password.isNotBlank() &&
        (confirmPassword.isEmpty() || confirmPassword == password)
    val canSubmit = if (mode == AuthTabMode.LOGIN) canSubmitLogin else canSubmitRegister

    fun triggerSubmit() {
        if (!canSubmit) return
        if (mode == AuthTabMode.REGISTER && confirmPassword.isNotEmpty() && confirmPassword != password) {
            localPasswordError = "两次输入的密码不一致"
            return
        }
        localPasswordError = null
        focusManager.clearFocus()
        if (mode == AuthTabMode.LOGIN) {
            onLogin(serverUrl, username, password)
        } else {
            onRegister(serverUrl, username, displayName, email, password, verificationCode)
        }
    }

    val fieldColors = OutlinedTextFieldDefaults.colors(
        focusedContainerColor = MaterialTheme.colorScheme.surfaceContainerLow,
        unfocusedContainerColor = MaterialTheme.colorScheme.surfaceContainerLow,
        focusedBorderColor = MaterialTheme.colorScheme.primary,
        unfocusedBorderColor = MaterialTheme.colorScheme.outlineVariant,
        focusedLeadingIconColor = MaterialTheme.colorScheme.primary,
        unfocusedLeadingIconColor = MaterialTheme.colorScheme.onSurfaceVariant,
    )

    Column(
        modifier = Modifier
            .fillMaxSize()
            .background(MaterialTheme.colorScheme.background)
            .statusBarsPadding()
            .navigationBarsPadding()
            .imePadding()
            .verticalScroll(rememberScrollState())
            .padding(horizontal = 24.dp, vertical = 24.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.SpaceBetween,
    ) {
        // 顶部栏：右对齐 40dp 圆形主题切换钮
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.End,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            ThemeToggleButton(
                onToggle = onToggleTheme,
                size = 40.dp,
                containerColor = MaterialTheme.colorScheme.surfaceContainerLow,
                borderColor = MaterialTheme.colorScheme.outlineVariant,
            )
        }

        // 中部品牌标识 + 28dp 认证卡片
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(vertical = 20.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            BrandRhinoIcon(
                size = 64.dp,
                cornerRadius = 20.dp,
            )
            Spacer(modifier = Modifier.height(12.dp))
            Text(
                text = "Universal Agent",
                style = MaterialTheme.typography.headlineLarge,
                color = MaterialTheme.colorScheme.onSurface,
                textAlign = TextAlign.Center,
            )
            Spacer(modifier = Modifier.height(6.dp))
            Text(
                text = "多轮对话 · 知识库检索 · 全双工实时语音",
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                textAlign = TextAlign.Center,
            )

            Spacer(modifier = Modifier.height(24.dp))

            // 28dp 圆角认证大卡片
            Surface(
                shape = FlDockShape,
                color = semantics.cardSurface,
                border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant),
                tonalElevation = 0.dp,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(24.dp),
                    verticalArrangement = Arrangement.spacedBy(16.dp),
                ) {
                    // 双段胶囊滑动 Tab（账号登录 / 创建账号）
                    SegmentedPillTabs(
                        items = AuthTabMode.entries,
                        selectedItem = mode,
                        labelProvider = { it.label },
                        onSelect = { next ->
                            if (mode != next) {
                                mode = next
                                localPasswordError = null
                                onClearMessages()
                            }
                        },
                        height = 42.dp,
                    )

                    OutlinedTextField(
                        value = username,
                        onValueChange = { username = it },
                        singleLine = true,
                        shape = FlInnerShape,
                        colors = fieldColors,
                        label = { Text(if (mode == AuthTabMode.LOGIN) "用户名或邮箱" else "用户名") },
                        leadingIcon = {
                            Icon(
                                imageVector = Icons.Rounded.Person,
                                contentDescription = null,
                                modifier = Modifier.size(20.dp),
                            )
                        },
                        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Next),
                        keyboardActions = KeyboardActions(
                            onNext = { focusManager.moveFocus(FocusDirection.Down) },
                        ),
                        modifier = Modifier.fillMaxWidth(),
                    )

                    // 创建账号平滑展开区（240ms）
                    AnimatedVisibility(
                        visible = mode == AuthTabMode.REGISTER,
                        enter = expandVertically(
                            animationSpec = tween(AppMotion.SurfaceEnterMs, easing = AppMotion.SurfaceEnterEasing),
                        ) + fadeIn(tween(AppMotion.SurfaceEnterMs)),
                        exit = shrinkVertically(
                            animationSpec = tween(AppMotion.SurfaceExitMs, easing = AppMotion.SurfaceExitEasing),
                        ) + fadeOut(tween(AppMotion.SurfaceExitMs)),
                    ) {
                        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                            OutlinedTextField(
                                value = displayName,
                                onValueChange = { displayName = it },
                                singleLine = true,
                                shape = FlInnerShape,
                                colors = fieldColors,
                                label = { Text("显示昵称（选填）") },
                                leadingIcon = {
                                    Icon(
                                        imageVector = Icons.Rounded.Badge,
                                        contentDescription = null,
                                        modifier = Modifier.size(20.dp),
                                    )
                                },
                                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Next),
                                keyboardActions = KeyboardActions(
                                    onNext = { focusManager.moveFocus(FocusDirection.Down) },
                                ),
                                modifier = Modifier.fillMaxWidth(),
                            )

                            OutlinedTextField(
                                value = email,
                                onValueChange = { email = it },
                                singleLine = true,
                                shape = FlInnerShape,
                                colors = fieldColors,
                                label = { Text("邮箱地址") },
                                leadingIcon = {
                                    Icon(
                                        imageVector = Icons.Rounded.Email,
                                        contentDescription = null,
                                        modifier = Modifier.size(20.dp),
                                    )
                                },
                                keyboardOptions = KeyboardOptions(
                                    keyboardType = KeyboardType.Email,
                                    imeAction = ImeAction.Next,
                                ),
                                keyboardActions = KeyboardActions(
                                    onNext = { focusManager.moveFocus(FocusDirection.Down) },
                                ),
                                modifier = Modifier.fillMaxWidth(),
                            )

                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                OutlinedTextField(
                                    value = verificationCode,
                                    onValueChange = { verificationCode = it },
                                    singleLine = true,
                                    shape = FlInnerShape,
                                    colors = fieldColors,
                                    label = { Text("邮箱验证码") },
                                    leadingIcon = {
                                        Icon(
                                            imageVector = Icons.Rounded.Key,
                                            contentDescription = null,
                                            modifier = Modifier.size(20.dp),
                                        )
                                    },
                                    keyboardOptions = KeyboardOptions(
                                        keyboardType = KeyboardType.Number,
                                        imeAction = ImeAction.Next,
                                    ),
                                    keyboardActions = KeyboardActions(
                                        onNext = { focusManager.moveFocus(FocusDirection.Down) },
                                    ),
                                    modifier = Modifier.weight(1f),
                                )
                                FilledTonalButton(
                                    onClick = {
                                        onSendVerificationCode(serverUrl, email) {
                                            cooldownSeconds = 60
                                        }
                                    },
                                    enabled = !isSendingCode && cooldownSeconds == 0 && email.isNotBlank() && serverUrl.isNotBlank(),
                                    shape = CircleShape,
                                    contentPadding = PaddingValues(horizontal = 14.dp, vertical = 14.dp),
                                ) {
                                    if (isSendingCode) {
                                        CircularProgressIndicator(
                                            modifier = Modifier.size(16.dp),
                                            strokeWidth = 2.dp,
                                        )
                                    } else {
                                        Text(
                                            text = if (cooldownSeconds > 0) "${cooldownSeconds}s" else "获取验证码",
                                            style = MaterialTheme.typography.labelMedium,
                                            maxLines = 1,
                                        )
                                    }
                                }
                            }
                        }
                    }

                    OutlinedTextField(
                        value = password,
                        onValueChange = {
                            password = it
                            localPasswordError = null
                        },
                        singleLine = true,
                        shape = FlInnerShape,
                        colors = fieldColors,
                        label = { Text("密码") },
                        leadingIcon = {
                            Icon(
                                imageVector = Icons.Rounded.Lock,
                                contentDescription = null,
                                modifier = Modifier.size(20.dp),
                            )
                        },
                        visualTransformation = if (passwordVisible) VisualTransformation.None else PasswordVisualTransformation(),
                        keyboardOptions = KeyboardOptions(
                            imeAction = if (mode == AuthTabMode.REGISTER) ImeAction.Next else ImeAction.Done,
                        ),
                        keyboardActions = KeyboardActions(
                            onNext = { focusManager.moveFocus(FocusDirection.Down) },
                            onDone = { triggerSubmit() },
                        ),
                        trailingIcon = {
                            IconButton(onClick = { passwordVisible = !passwordVisible }) {
                                Icon(
                                    imageVector = if (passwordVisible) Icons.Rounded.VisibilityOff else Icons.Rounded.Visibility,
                                    contentDescription = if (passwordVisible) "隐藏密码" else "显示密码",
                                    modifier = Modifier.size(20.dp),
                                )
                            }
                        },
                        modifier = Modifier.fillMaxWidth(),
                    )

                    AnimatedVisibility(
                        visible = mode == AuthTabMode.REGISTER,
                        enter = expandVertically(
                            animationSpec = tween(AppMotion.SurfaceEnterMs, easing = AppMotion.SurfaceEnterEasing),
                        ) + fadeIn(tween(AppMotion.SurfaceEnterMs)),
                        exit = shrinkVertically(
                            animationSpec = tween(AppMotion.SurfaceExitMs, easing = AppMotion.SurfaceExitEasing),
                        ) + fadeOut(tween(AppMotion.SurfaceExitMs)),
                    ) {
                        OutlinedTextField(
                            value = confirmPassword,
                            onValueChange = {
                                confirmPassword = it
                                localPasswordError = if (it.isNotEmpty() && it != password) "两次输入的密码不一致" else null
                            },
                            singleLine = true,
                            shape = FlInnerShape,
                            colors = fieldColors,
                            label = { Text("确认密码") },
                            leadingIcon = {
                                Icon(
                                    imageVector = Icons.Rounded.Lock,
                                    contentDescription = null,
                                    modifier = Modifier.size(20.dp),
                                )
                            },
                            visualTransformation = if (passwordVisible) VisualTransformation.None else PasswordVisualTransformation(),
                            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
                            keyboardActions = KeyboardActions(onDone = { triggerSubmit() }),
                            isError = localPasswordError != null,
                            modifier = Modifier.fillMaxWidth(),
                        )
                    }

                    // 服务器地址折叠胶囊
                    Surface(
                        shape = CircleShape,
                        color = MaterialTheme.colorScheme.surfaceContainerLow,
                        border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant),
                        onClick = { showServerEditor = !showServerEditor },
                    ) {
                        Row(
                            modifier = Modifier.padding(horizontal = 12.dp, vertical = 7.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            Icon(
                                imageVector = Icons.Rounded.Cloud,
                                contentDescription = null,
                                tint = MaterialTheme.colorScheme.primary,
                                modifier = Modifier.size(15.dp),
                            )
                            Text(
                                text = if (showServerEditor) "收起服务器设置" else serverUrl,
                                style = AppMonoTypography.monoSmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.weight(1f, fill = false),
                            )
                            Icon(
                                imageVector = if (showServerEditor) Icons.Rounded.ExpandLess else Icons.Rounded.ExpandMore,
                                contentDescription = null,
                                tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                modifier = Modifier.size(16.dp),
                            )
                        }
                    }

                    AnimatedVisibility(
                        visible = showServerEditor,
                        enter = expandVertically(tween(AppMotion.SurfaceEnterMs)) + fadeIn(tween(AppMotion.SurfaceEnterMs)),
                        exit = shrinkVertically(tween(AppMotion.SurfaceExitMs)) + fadeOut(tween(AppMotion.SurfaceExitMs)),
                    ) {
                        OutlinedTextField(
                            value = serverUrl,
                            onValueChange = { serverUrl = it },
                            singleLine = true,
                            shape = FlInnerShape,
                            colors = fieldColors,
                            label = { Text("后端地址（如 https://agent.wdg.ccwu.cc）") },
                            modifier = Modifier.fillMaxWidth(),
                        )
                    }

                    AnimatedVisibility(visible = !infoMessage.isNullOrBlank()) {
                        infoMessage?.let { info ->
                            Surface(
                                shape = RoundedCornerShape(12.dp),
                                color = MaterialTheme.colorScheme.secondaryContainer,
                                border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant),
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                Row(
                                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                                ) {
                                    Icon(
                                        imageVector = Icons.Rounded.CheckCircleOutline,
                                        contentDescription = null,
                                        tint = semantics.success,
                                        modifier = Modifier.size(16.dp),
                                    )
                                    Text(
                                        text = info,
                                        style = MaterialTheme.typography.bodySmall,
                                        color = MaterialTheme.colorScheme.onSecondaryContainer,
                                    )
                                }
                            }
                        }
                    }

                    val activeError = localPasswordError ?: errorMessage
                    AnimatedVisibility(visible = !activeError.isNullOrBlank()) {
                        activeError?.let { err ->
                            Surface(
                                shape = RoundedCornerShape(12.dp),
                                color = MaterialTheme.colorScheme.errorContainer,
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                Row(
                                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                                ) {
                                    Icon(
                                        imageVector = Icons.Rounded.ErrorOutline,
                                        contentDescription = null,
                                        tint = MaterialTheme.colorScheme.error,
                                        modifier = Modifier.size(16.dp),
                                    )
                                    Text(
                                        text = err,
                                        style = MaterialTheme.typography.bodySmall,
                                        color = MaterialTheme.colorScheme.onErrorContainer,
                                    )
                                }
                            }
                        }
                    }

                    // 48dp 全宽胶囊主提交按钮
                    Button(
                        onClick = { triggerSubmit() },
                        enabled = canSubmit,
                        shape = CircleShape,
                        colors = ButtonDefaults.buttonColors(
                            containerColor = MaterialTheme.colorScheme.primary,
                            contentColor = MaterialTheme.colorScheme.onPrimary,
                        ),
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(48.dp),
                    ) {
                        if (isLoading) {
                            CircularProgressIndicator(
                                modifier = Modifier.size(18.dp),
                                strokeWidth = 2.dp,
                                color = MaterialTheme.colorScheme.onPrimary,
                            )
                            Spacer(modifier = Modifier.width(8.dp))
                            Text(
                                text = if (mode == AuthTabMode.LOGIN) "正在登录…" else "正在注册…",
                                style = MaterialTheme.typography.labelLarge,
                            )
                        } else {
                            Text(
                                text = if (mode == AuthTabMode.LOGIN) "登录" else "注册并登录",
                                style = MaterialTheme.typography.labelLarge,
                                fontWeight = FontWeight.SemiBold,
                            )
                        }
                    }
                }
            }
        }

        // 底部等宽版本行
        Text(
            text = "v${BuildConfig.VERSION_NAME} (${BuildConfig.VERSION_CODE})",
            style = AppMonoTypography.monoSmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            textAlign = TextAlign.Center,
        )
    }
}
