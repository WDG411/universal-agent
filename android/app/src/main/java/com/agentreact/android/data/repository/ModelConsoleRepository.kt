package com.agentreact.android.data.repository

import com.agentreact.android.core.network.AuthorizedHttpTransport
import com.agentreact.android.core.network.ImportBailianResponse
import com.agentreact.android.core.network.ModelConsoleResponse
import com.agentreact.android.core.network.ModelCreateRequest
import com.agentreact.android.core.network.ModelDeleteRequest
import com.agentreact.android.core.network.ModelMetaResponse
import com.agentreact.android.core.network.ModelSaveResponse
import com.agentreact.android.core.network.ModelTestConnectionRequest
import com.agentreact.android.core.network.ModelTestConnectionResponse
import com.agentreact.android.core.network.ModelUpdateRequest
import com.agentreact.android.core.network.OkResponse
import com.agentreact.android.core.network.PlatformCreateRequest
import com.agentreact.android.core.network.PlatformDeleteRequest
import com.agentreact.android.core.network.PlatformKeyRequest
import com.agentreact.android.core.network.RoleUpdateRequest
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject

/**
 * 模型配置控制台领域仓储：
 * - 负责对话页模型目录（/meta/models）及模型控制台的平台/模型/默认职责/百炼一键导入；
 * - 敏感凭据拉取接口通过 SEC-02 `X-Client-Pubkey` 与 `enc:v1:...` 混合信封严格 Fail-Closed 解密。
 */
class ModelConsoleRepository(
    private val transport: AuthorizedHttpTransport,
) {
    suspend fun fetchModelCatalog(): ModelMetaResponse =
        transport.getJson("/meta/models")

    suspend fun fetchModelConsole(): ModelConsoleResponse =
        transport.getJson("/models/list?include_secrets=false")

    /**
     * 拉取包含加密凭据的模型平台配置，携带 `X-Client-Pubkey` 并在本地按 SEC-02 解密 `enc:v1:...` 密文。
     */
    suspend fun fetchModelConsoleWithSecrets(): ModelConsoleResponse {
        val raw = transport.getJson<ModelConsoleResponse>(
            path = "/models/list?include_secrets=true",
            withClientPubkey = true,
        )
        val decryptedPlatforms = raw.platforms.map { platform ->
            val sealedKey = platform.apiKey
            if (sealedKey.isNullOrBlank()) {
                platform
            } else {
                platform.copy(apiKey = transport.decryptSecretEnvelope(sealedKey))
            }
        }
        return raw.copy(platforms = decryptedPlatforms)
    }

    suspend fun createPlatform(
        name: String,
        provider: String,
        baseUrl: String?,
        apiKey: String?,
    ): OkResponse = transport.postJson(
        "/models/platforms/create",
        PlatformCreateRequest(
            name = name.trim(),
            provider = provider,
            baseUrl = baseUrl?.trim()?.ifBlank { null },
            apiKey = apiKey?.trim()?.ifBlank { null },
        ),
    )

    suspend fun updatePlatform(
        id: String,
        name: String,
        provider: String,
        baseUrl: String?,
        apiKey: String?,
        clearApiKey: Boolean = false,
    ): ModelSaveResponse {
        val bodyObj = buildJsonObject {
            put("id", JsonPrimitive(id))
            put("name", JsonPrimitive(name.trim()))
            put("provider", JsonPrimitive(provider))
            val trimmedUrl = baseUrl?.trim().orEmpty()
            if (trimmedUrl.isNotEmpty()) {
                put("base_url", JsonPrimitive(trimmedUrl))
            } else {
                put("base_url", JsonNull)
            }
            if (clearApiKey) {
                put("api_key", JsonNull)
            } else {
                val trimmedKey = apiKey?.trim().orEmpty()
                if (trimmedKey.isNotEmpty()) {
                    put("api_key", JsonPrimitive(trimmedKey))
                }
            }
        }
        return transport.postRawJson("/models/platforms/update", bodyObj.toString())
    }

    suspend fun deletePlatform(id: String, force: Boolean = false): OkResponse =
        transport.postJson("/models/platforms/delete", PlatformDeleteRequest(id = id, force = force))

    suspend fun importBailianModels(platformId: String): ImportBailianResponse =
        transport.postJson("/models/platforms/import-bailian", PlatformKeyRequest(id = platformId))

    suspend fun createModel(request: ModelCreateRequest): OkResponse =
        transport.postJson("/models/create", request)

    suspend fun updateModel(request: ModelUpdateRequest): ModelSaveResponse =
        transport.postJson("/models/update", request)

    suspend fun deleteModel(id: String, force: Boolean = false): OkResponse =
        transport.postJson("/models/delete", ModelDeleteRequest(id = id, force = force))

    suspend fun setDefaultModelRole(role: String, modelId: String): OkResponse =
        transport.postJson("/models/set-role", RoleUpdateRequest(role = role, modelId = modelId))

    suspend fun testConnection(
        platformId: String? = null,
        baseUrl: String? = null,
        apiKey: String? = null,
    ): ModelTestConnectionResponse = transport.postJson(
        "/models/test-connection",
        ModelTestConnectionRequest(
            platformId = platformId?.trim()?.ifBlank { null },
            baseUrl = baseUrl?.trim()?.ifBlank { null },
            apiKey = apiKey?.trim()?.ifBlank { null },
        ),
    )
}
