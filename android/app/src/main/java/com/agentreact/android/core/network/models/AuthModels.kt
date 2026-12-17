package com.agentreact.android.core.network

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

@Serializable
data class LoginRequest(
    val username: String,
    val password: String,
)

@Serializable
data class SendVerificationCodeRequest(
    val email: String,
)

@Serializable
data class SendVerificationCodeResponse(
    val sent: Boolean = true,
    @SerialName("expires_in") val expiresIn: Int = 600,
)

@Serializable
data class RegisterRequest(
    val username: String,
    @SerialName("display_name") val displayName: String = "",
    val email: String,
    val password: String,
    @SerialName("verification_code") val verificationCode: String = "",
)

@Serializable
data class LoginResponse(
    @SerialName("access_token") val accessToken: String = "",
    @SerialName("token_type") val tokenType: String = "bearer",
    val user: UserInfo? = null,
)

@Serializable
data class UserInfo(
    val id: Int = 0,
    val username: String,
    @SerialName("display_name") val displayName: String = "",
    val email: String = "",
    val role: String = "",
    val roles: List<String> = emptyList(),
    val permissions: List<String> = emptyList(),
    @SerialName("is_active") val isActive: Boolean = true,
    @SerialName("created_at") val createdAt: String = "",
) {
    val isAdmin: Boolean
        get() = role.equals("admin", ignoreCase = true) ||
            roles.any { it.equals("admin", ignoreCase = true) }
}

@Serializable
data class UpdateProfileRequest(
    @SerialName("display_name") val displayName: String,
)

@Serializable
data class ChangePasswordRequest(
    @SerialName("old_password") val oldPassword: String,
    @SerialName("new_password") val newPassword: String,
)

@Serializable
data class ChangePasswordResponse(
    val changed: Boolean = true,
    @SerialName("password_key_version") val passwordKeyVersion: Int = 1,
)

data class LoginSessionResult(
    val response: LoginResponse,
    val refreshToken: String,
)

@Serializable
data class OkResponse(
    val ok: Boolean = true,
    val deleted: Boolean = false,
)
