package com.agentreact.android.core.network

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

@Serializable
data class LoginRequest(
    val username: String,
    val password: String,
)

@Serializable
data class LoginResponse(
    @SerialName("access_token") val accessToken: String,
    @SerialName("token_type") val tokenType: String = "bearer",
    val user: UserInfo? = null,
)

@Serializable
data class UserInfo(
    val id: Int,
    val username: String,
    val email: String = "",
    val roles: List<String> = emptyList(),
    val permissions: List<String> = emptyList(),
)

data class LoginSessionResult(
    val response: LoginResponse,
    val refreshToken: String,
)

@Serializable
data class OkResponse(
    val ok: Boolean = true,
)
