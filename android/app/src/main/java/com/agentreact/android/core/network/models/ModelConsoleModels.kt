package com.agentreact.android.core.network

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

@Serializable
data class ModelRoleOption(
    val role: String,
    val label: String,
    val kind: String = "chat",
    val group: String = "graph",
    @SerialName("default_model") val defaultModel: String = "",
    val models: List<String> = emptyList(),
)

@Serializable
data class ModelMetaResponse(
    @SerialName("loaded_models") val loadedModels: List<String> = emptyList(),
    val roles: Map<String, String> = emptyMap(),
    @SerialName("role_options") val roleOptions: List<ModelRoleOption> = emptyList(),
    @SerialName("model_labels") val modelLabels: Map<String, String> = emptyMap(),
)

@Serializable
data class ModelSaveResponse(
    val ok: Boolean = true,
    @SerialName("reindex_documents") val reindexDocuments: Int = 0,
)

@Serializable
data class ImportBailianResponse(
    val ok: Boolean = true,
    @SerialName("added_models") val addedModels: Int = 0,
)

@Serializable
data class ProviderViewItem(
    val name: String,
    val label: String,
    val kinds: List<String> = emptyList(),
    @SerialName("requires_api_key") val requiresApiKey: Boolean = true,
    @SerialName("default_base_url") val defaultBaseUrl: String = "",
)

@Serializable
data class PlatformViewItem(
    val id: String,
    val name: String,
    val provider: String,
    @SerialName("base_url") val baseUrl: String? = null,
    @SerialName("has_api_key") val hasApiKey: Boolean = false,
    @SerialName("api_key") val apiKey: String? = null,
)

@Serializable
data class ModelViewItem(
    val id: String,
    @SerialName("display_name") val displayName: String,
    @SerialName("upstream_name") val upstreamName: String,
    @SerialName("platform_id") val platformId: String,
    val kind: String = "chat",
    val enabled: Boolean = true,
    val temperature: Float? = null,
    @SerialName("max_tokens") val maxTokens: Int? = null,
    @SerialName("disable_thinking") val disableThinking: Boolean = false,
    val dimensions: Int? = null,
    @SerialName("quota_total") val quotaTotal: Long? = null,
    @SerialName("quota_used") val quotaUsed: Long = 0L,
    @SerialName("quota_remaining") val quotaRemaining: Long? = null,
    @SerialName("quota_unit") val quotaUnit: String? = null,
    @SerialName("quota_exhausted") val quotaExhausted: Boolean = false,
)

@Serializable
data class RoleViewItem(
    val role: String,
    val label: String,
    val kind: String = "chat",
    val group: String = "graph",
    @SerialName("model_id") val modelId: String = "",
)

@Serializable
data class ModelConsoleResponse(
    @SerialName("can_manage") val canManage: Boolean = false,
    val models: List<ModelViewItem> = emptyList(),
    val platforms: List<PlatformViewItem> = emptyList(),
    val providers: List<ProviderViewItem> = emptyList(),
    val roles: List<RoleViewItem> = emptyList(),
)

@Serializable
data class PlatformCreateRequest(
    val name: String,
    val provider: String,
    @SerialName("base_url") val baseUrl: String? = null,
    @SerialName("api_key") val apiKey: String? = null,
)

@Serializable
data class PlatformDeleteRequest(
    val id: String,
    val force: Boolean = false,
)

@Serializable
data class PlatformKeyRequest(
    val id: String,
)

@Serializable
data class ModelCreateRequest(
    @SerialName("display_name") val displayName: String,
    @SerialName("upstream_name") val upstreamName: String,
    @SerialName("platform_id") val platformId: String,
    val kind: String,
    val enabled: Boolean = true,
    val temperature: Float? = null,
    @SerialName("max_tokens") val maxTokens: Int? = null,
    @SerialName("disable_thinking") val disableThinking: Boolean = false,
    val dimensions: Int? = null,
)

@Serializable
data class ModelUpdateRequest(
    val id: String,
    @SerialName("display_name") val displayName: String,
    @SerialName("upstream_name") val upstreamName: String,
    @SerialName("platform_id") val platformId: String,
    val kind: String,
    val enabled: Boolean = true,
    val temperature: Float? = null,
    @SerialName("max_tokens") val maxTokens: Int? = null,
    @SerialName("disable_thinking") val disableThinking: Boolean = false,
    val dimensions: Int? = null,
)

@Serializable
data class ModelDeleteRequest(
    val id: String,
    val force: Boolean = false,
)

@Serializable
data class RoleUpdateRequest(
    val role: String,
    @SerialName("model_id") val modelId: String,
)

@Serializable
data class ModelTestConnectionRequest(
    @SerialName("platform_id") val platformId: String? = null,
    @SerialName("base_url") val baseUrl: String? = null,
    @SerialName("api_key") val apiKey: String? = null,
)

@Serializable
data class ModelTestConnectionResponse(
    val ok: Boolean = false,
    @SerialName("status_code") val statusCode: Int = 0,
    @SerialName("latency_ms") val latencyMs: Long = 0L,
    val detail: String = "",
)
