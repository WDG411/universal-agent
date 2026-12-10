package com.agentreact.android.data.repository

import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.AuthorizedHttpTransport
import com.agentreact.android.core.network.LoginRequest
import com.agentreact.android.core.network.LoginResponse
import com.agentreact.android.core.network.LoginSessionResult
import com.agentreact.android.core.network.PreferencesStore
import com.agentreact.android.core.network.UserInfo
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.encodeToString
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import java.io.IOException

/**
 * 认证与会话持久层：
 * - 统一管理服务端地址规范化、`/auth/login` 鉴权、`agent_refresh` Cookie 提取与本地 DataStore 落盘事务；
 * - 提供当前用户信息查询与会话清理能力。
 */
class AuthRepository(
    private val transport: AuthorizedHttpTransport,
    private val prefsStore: PreferencesStore,
    private val onLivePrefsUpdated: ((AppPreferences) -> AppPreferences) -> Unit,
    private val currentPrefsProvider: () -> AppPreferences,
) {
    suspend fun login(
        serverUrl: String,
        username: String,
        password: String,
    ): LoginSessionResult {
        val cleanedUrl = serverUrl.trim().trimEnd('/')
        if (cleanedUrl.isNotBlank() && cleanedUrl != currentPrefsProvider().serverUrl) {
            prefsStore.updateServerUrl(cleanedUrl)
            onLivePrefsUpdated { it.copy(serverUrl = cleanedUrl) }
        }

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
        prefsStore.saveSession(
            token = session.response.accessToken,
            username = resolvedName,
            refreshToken = session.refreshToken,
        )
        return session
    }

    suspend fun fetchMe(): UserInfo = transport.getJson("/auth/me")

    suspend fun clearSession() {
        onLivePrefsUpdated { it.copy(accessToken = "", refreshToken = "") }
        prefsStore.clearSession()
    }
}
