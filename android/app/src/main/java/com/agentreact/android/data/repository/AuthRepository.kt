package com.agentreact.android.data.repository

import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.AuthorizedHttpTransport
import com.agentreact.android.core.network.ChangePasswordRequest
import com.agentreact.android.core.network.ChangePasswordResponse
import com.agentreact.android.core.network.LoginRequest
import com.agentreact.android.core.network.LoginResponse
import com.agentreact.android.core.network.LoginSessionResult
import com.agentreact.android.core.network.PreferencesStore
import com.agentreact.android.core.network.RegisterRequest
import com.agentreact.android.core.network.SendVerificationCodeRequest
import com.agentreact.android.core.network.SendVerificationCodeResponse
import com.agentreact.android.core.network.UpdateProfileRequest
import com.agentreact.android.core.network.UserInfo
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.encodeToString
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import java.io.IOException
import java.util.concurrent.TimeUnit

/**
 * 认证与会话持久层：
 * - 统一管理 `/auth/login` 鉴权、`/auth/send-code` 与 `/auth/register` 注册、`agent_refresh` Cookie 提取与本地 DataStore 落盘事务；
 * - 提供当前用户信息查询、个人资料更新（PATCH /auth/me）、改密（POST /auth/change-password）、后端登出吊销与本地会话清理能力。
 */
class AuthRepository(
    private val transport: AuthorizedHttpTransport,
    private val saveSession: suspend (token: String, username: String, refreshToken: String) -> Unit,
    private val updateStoredUsername: suspend (String) -> Unit,
    private val clearStoredSession: suspend () -> Unit,
    private val onLivePrefsUpdated: ((AppPreferences) -> AppPreferences) -> Unit,
    private val currentPrefsProvider: () -> AppPreferences,
) {
    constructor(
        transport: AuthorizedHttpTransport,
        prefsStore: PreferencesStore,
        onLivePrefsUpdated: ((AppPreferences) -> AppPreferences) -> Unit,
        currentPrefsProvider: () -> AppPreferences,
    ) : this(
        transport = transport,
        saveSession = { token, username, refreshToken ->
            prefsStore.saveSession(token = token, username = username, refreshToken = refreshToken)
        },
        updateStoredUsername = { username -> prefsStore.updateUsername(username) },
        clearStoredSession = { prefsStore.clearSession() },
        onLivePrefsUpdated = onLivePrefsUpdated,
        currentPrefsProvider = currentPrefsProvider,
    )
    suspend fun login(
        username: String,
        password: String,
    ): LoginSessionResult {
        val session = withContext(Dispatchers.IO) {
            val trimmedUser = username.trim()
            val body = transport.json.encodeToString(LoginRequest(trimmedUser, password))
                .toRequestBody(AuthorizedHttpTransport.JSON_MEDIA)
            val req = Request.Builder()
                .url(transport.apiUrl("/auth/login"))
                .post(body)
                .build()
            transport.httpClient.newCall(req).execute().use { resp ->
                val raw = resp.body?.string().orEmpty()
                if (!resp.isSuccessful) {
                    throw IOException("HTTP ${resp.code}: ${raw.take(200)}")
                }
                val parsed = transport.json.decodeFromString<LoginResponse>(raw)
                val refreshToken = transport.extractRefreshCookie(resp.headers)
                LoginSessionResult(response = parsed, refreshToken = refreshToken)
            }
        }

        val resolvedName = session.response.user?.username ?: username.trim()
        onLivePrefsUpdated {
            it.copy(
                accessToken = session.response.accessToken,
                refreshToken = session.refreshToken,
                username = resolvedName,
            )
        }
        saveSession(
            session.response.accessToken,
            resolvedName,
            session.refreshToken,
        )
        return session
    }

    suspend fun sendVerificationCode(
        email: String,
    ): SendVerificationCodeResponse {
        return withContext(Dispatchers.IO) {
            val body = transport.json
                .encodeToString(SendVerificationCodeRequest(email = email.trim()))
                .toRequestBody(AuthorizedHttpTransport.JSON_MEDIA)
            val req = Request.Builder()
                .url(transport.apiUrl("/auth/send-code"))
                .post(body)
                .build()
            transport.httpClient.newCall(req).execute().use { resp ->
                val raw = resp.body?.string().orEmpty()
                if (!resp.isSuccessful) {
                    throw IOException("HTTP ${resp.code}: ${raw.take(200)}")
                }
                if (raw.isBlank()) {
                    SendVerificationCodeResponse()
                } else {
                    transport.json.decodeFromString<SendVerificationCodeResponse>(raw)
                }
            }
        }
    }

    suspend fun register(
        username: String,
        displayName: String,
        email: String,
        password: String,
        verificationCode: String,
    ): LoginSessionResult {
        val session = withContext(Dispatchers.IO) {
            val payload = RegisterRequest(
                username = username.trim(),
                displayName = displayName.trim().ifBlank { username.trim() },
                email = email.trim(),
                password = password,
                verificationCode = verificationCode.trim(),
            )
            val body = transport.json.encodeToString(payload)
                .toRequestBody(AuthorizedHttpTransport.JSON_MEDIA)
            val req = Request.Builder()
                .url(transport.apiUrl("/auth/register"))
                .post(body)
                .build()
            transport.httpClient.newCall(req).execute().use { resp ->
                val raw = resp.body?.string().orEmpty()
                if (!resp.isSuccessful) {
                    throw IOException("HTTP ${resp.code}: ${raw.take(200)}")
                }
                val parsed = transport.json.decodeFromString<LoginResponse>(raw)
                val refreshToken = transport.extractRefreshCookie(resp.headers)
                LoginSessionResult(response = parsed, refreshToken = refreshToken)
            }
        }

        if (session.response.accessToken.isNotBlank()) {
            val resolvedName = session.response.user?.username ?: username.trim()
            onLivePrefsUpdated {
                it.copy(
                    accessToken = session.response.accessToken,
                    refreshToken = session.refreshToken,
                    username = resolvedName,
                )
            }
            saveSession(
                session.response.accessToken,
                resolvedName,
                session.refreshToken,
            )
        }
        return session
    }

    suspend fun fetchMe(): UserInfo = transport.getJson("/auth/me")

    suspend fun updateProfile(displayName: String): UserInfo {
        val trimmed = displayName.trim()
        val updated = transport.patchJson<UpdateProfileRequest, UserInfo>(
            "/auth/me",
            UpdateProfileRequest(displayName = trimmed),
        )
        val resolvedName = updated.username.ifBlank { trimmed }
        onLivePrefsUpdated { it.copy(username = resolvedName) }
        updateStoredUsername(resolvedName)
        return updated
    }

    suspend fun changePassword(oldPassword: String, newPassword: String): ChangePasswordResponse =
        transport.postJson(
            "/auth/change-password",
            ChangePasswordRequest(oldPassword = oldPassword, newPassword = newPassword),
        )

    /**
     * 主动登出：best-effort 调用 `POST /api/auth/logout` 吊销服务端会话与 Refresh Token
     *（捕获所有网络/401/超时异常不阻塞登出），随后清空本地 DataStore 与内存态。
     */
    suspend fun logout() {
        val prefs = currentPrefsProvider()
        if (prefs.accessToken.isNotBlank() || prefs.refreshToken.isNotBlank()) {
            withContext(Dispatchers.IO) {
                runCatching {
                    val reqBuilder = Request.Builder()
                        .url(transport.apiUrl("/auth/logout"))
                        .post("".toRequestBody(AuthorizedHttpTransport.JSON_MEDIA))
                    if (prefs.accessToken.isNotBlank()) {
                        reqBuilder.header("Authorization", "Bearer ${prefs.accessToken}")
                    }
                    if (prefs.refreshToken.isNotBlank()) {
                        reqBuilder.header("Cookie", "agent_refresh=${prefs.refreshToken}")
                    }
                    val logoutClient = transport.httpClient.newBuilder()
                        .connectTimeout(5, TimeUnit.SECONDS)
                        .readTimeout(5, TimeUnit.SECONDS)
                        .writeTimeout(5, TimeUnit.SECONDS)
                        .build()
                    logoutClient.newCall(reqBuilder.build()).execute().close()
                }
            }
        }
        clearSession()
    }

    suspend fun clearSession() {
        onLivePrefsUpdated { it.copy(accessToken = "", refreshToken = "") }
        clearStoredSession()
    }
}
