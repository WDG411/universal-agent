package com.agentreact.android.core.network

import android.content.Context
import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.booleanPreferencesKey
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.floatPreferencesKey
import androidx.datastore.preferences.core.stringPreferencesKey
import androidx.datastore.preferences.core.stringSetPreferencesKey
import androidx.datastore.preferences.preferencesDataStore
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.map
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json

private val Context.dataStore: DataStore<Preferences> by preferencesDataStore(name = "agent_voice_prefs")

private const val DEFAULT_SERVER_URL = "https://agent.wdg.ccwu.cc"
const val DEFAULT_ASR_MODEL_ID = "local:sensevoice-small"
const val DEFAULT_SYSTEM_VOICE_ID = "local:edge-tts:zh-CN-XiaoxiaoNeural"

enum class ThemeMode { SYSTEM, LIGHT, DARK }

data class AppPreferences(
    val serverUrl: String = DEFAULT_SERVER_URL,
    val accessToken: String = "",
    val refreshToken: String = "",
    val username: String = "",
    val themeMode: ThemeMode = ThemeMode.SYSTEM,
    val dynamicColor: Boolean = true,
    val amoledPureBlack: Boolean = false,
    val accentKey: String = "ocean",
    val selectedAsrId: String = DEFAULT_ASR_MODEL_ID,
    val selectedVoiceId: String = DEFAULT_SYSTEM_VOICE_ID,
    val selectedVoiceIsSystem: Boolean = true,
    val speechSpeed: Float = 1.0f,
    val mountedKbIds: Set<String> = emptySet(),
    val selectedModels: Map<String, String> = emptyMap(),
    val dismissedAnnouncementKeys: Set<String> = emptySet(),
    val autoDownloadUpdates: Boolean = true,
)

class PreferencesStore(private val context: Context) {

    private val json = Json { ignoreUnknownKeys = true }

    private object Keys {
        val SERVER_URL = stringPreferencesKey("server_url")
        val ACCESS_TOKEN = stringPreferencesKey("access_token")
        val REFRESH_TOKEN = stringPreferencesKey("refresh_token")
        val USERNAME = stringPreferencesKey("username")
        val THEME_MODE = stringPreferencesKey("theme_mode")
        val DYNAMIC_COLOR = booleanPreferencesKey("dynamic_color")
        val AMOLED_PURE_BLACK = booleanPreferencesKey("amoled_pure_black")
        val ACCENT_KEY = stringPreferencesKey("accent_key")
        val SELECTED_ASR_ID = stringPreferencesKey("selected_asr_id")
        val SELECTED_VOICE_ID = stringPreferencesKey("selected_voice_id")
        val SELECTED_VOICE_IS_SYSTEM = booleanPreferencesKey("selected_voice_is_system")
        val SPEECH_SPEED = floatPreferencesKey("speech_speed")
        val MOUNTED_KB_IDS = stringSetPreferencesKey("mounted_kb_ids")
        val SELECTED_MODELS_JSON = stringPreferencesKey("selected_models_json")
        val DISMISSED_ANNOUNCEMENTS = stringSetPreferencesKey("dismissed_announcements")
        val AUTO_DOWNLOAD_UPDATES = booleanPreferencesKey("auto_download_updates")
    }

    val preferences: Flow<AppPreferences> = context.dataStore.data.map { prefs ->
        val rawUrl = prefs[Keys.SERVER_URL]?.trim()?.trimEnd('/')
        val normalizedUrl = when {
            rawUrl.isNullOrBlank() -> DEFAULT_SERVER_URL
            rawUrl == "https://agent.wdg.ccwu.cc:8444" -> DEFAULT_SERVER_URL
            else -> rawUrl
        }
        val rawAsr = prefs[Keys.SELECTED_ASR_ID]
        val normalizedAsr = when {
            rawAsr.isNullOrBlank() || rawAsr == "local/sensevoice-small" -> DEFAULT_ASR_MODEL_ID
            else -> rawAsr
        }
        val rawVoice = prefs[Keys.SELECTED_VOICE_ID]
        val normalizedVoice = when {
            rawVoice.isNullOrBlank() || rawVoice == "edge/zh-cn-xiaoxiao" -> DEFAULT_SYSTEM_VOICE_ID
            else -> rawVoice
        }
        val decodedModels = prefs[Keys.SELECTED_MODELS_JSON]
            ?.takeIf { it.isNotBlank() }
            ?.let { raw -> runCatching { json.decodeFromString<Map<String, String>>(raw) }.getOrNull() }
            ?: emptyMap()
        AppPreferences(
            serverUrl = normalizedUrl,
            accessToken = prefs[Keys.ACCESS_TOKEN] ?: "",
            refreshToken = prefs[Keys.REFRESH_TOKEN] ?: "",
            username = prefs[Keys.USERNAME] ?: "",
            themeMode = prefs[Keys.THEME_MODE]?.let { runCatching { ThemeMode.valueOf(it) }.getOrNull() } ?: ThemeMode.SYSTEM,
            dynamicColor = prefs[Keys.DYNAMIC_COLOR] ?: true,
            amoledPureBlack = prefs[Keys.AMOLED_PURE_BLACK] ?: false,
            accentKey = prefs[Keys.ACCENT_KEY] ?: "ocean",
            selectedAsrId = normalizedAsr,
            selectedVoiceId = normalizedVoice,
            selectedVoiceIsSystem = prefs[Keys.SELECTED_VOICE_IS_SYSTEM] ?: true,
            speechSpeed = prefs[Keys.SPEECH_SPEED] ?: 1.0f,
            mountedKbIds = prefs[Keys.MOUNTED_KB_IDS] ?: emptySet(),
            selectedModels = decodedModels,
            dismissedAnnouncementKeys = prefs[Keys.DISMISSED_ANNOUNCEMENTS] ?: emptySet(),
            autoDownloadUpdates = prefs[Keys.AUTO_DOWNLOAD_UPDATES] ?: true,
        )
    }

    suspend fun updateServerUrl(url: String) {
        context.dataStore.edit { it[Keys.SERVER_URL] = url.trim().trimEnd('/') }
    }

    suspend fun saveSession(token: String, username: String, refreshToken: String = "") {
        context.dataStore.edit {
            it[Keys.ACCESS_TOKEN] = token
            it[Keys.REFRESH_TOKEN] = refreshToken
            it[Keys.USERNAME] = username
        }
    }

    suspend fun updateTokens(accessToken: String, refreshToken: String) {
        context.dataStore.edit {
            it[Keys.ACCESS_TOKEN] = accessToken
            if (refreshToken.isNotBlank()) {
                it[Keys.REFRESH_TOKEN] = refreshToken
            }
        }
    }

    suspend fun clearSession() {
        context.dataStore.edit {
            it[Keys.ACCESS_TOKEN] = ""
            it[Keys.REFRESH_TOKEN] = ""
        }
    }

    suspend fun updateTheme(mode: ThemeMode? = null, dynamicColor: Boolean? = null, amoledPureBlack: Boolean? = null, accentKey: String? = null) {
        context.dataStore.edit { prefs ->
            mode?.let { prefs[Keys.THEME_MODE] = it.name }
            dynamicColor?.let { prefs[Keys.DYNAMIC_COLOR] = it }
            amoledPureBlack?.let { prefs[Keys.AMOLED_PURE_BLACK] = it }
            accentKey?.let { prefs[Keys.ACCENT_KEY] = it }
        }
    }

    suspend fun updateVoiceSelection(asrId: String? = null, voiceId: String? = null, isSystem: Boolean? = null, speed: Float? = null) {
        context.dataStore.edit { prefs ->
            asrId?.let { prefs[Keys.SELECTED_ASR_ID] = it }
            voiceId?.let { prefs[Keys.SELECTED_VOICE_ID] = it }
            isSystem?.let { prefs[Keys.SELECTED_VOICE_IS_SYSTEM] = it }
            speed?.let { prefs[Keys.SPEECH_SPEED] = it.coerceIn(0.8f, 1.4f) }
        }
    }

    suspend fun toggleKnowledgeBase(kbId: String) {
        context.dataStore.edit { prefs ->
            val current = prefs[Keys.MOUNTED_KB_IDS] ?: emptySet()
            prefs[Keys.MOUNTED_KB_IDS] = if (kbId in current) current - kbId else current + kbId
        }
    }

    suspend fun updateRoleModel(role: String, modelId: String?) {
        context.dataStore.edit { prefs ->
            val current = prefs[Keys.SELECTED_MODELS_JSON]
                ?.takeIf { it.isNotBlank() }
                ?.let { raw -> runCatching { json.decodeFromString<Map<String, String>>(raw) }.getOrNull() }
                ?.toMutableMap()
                ?: mutableMapOf()
            if (modelId.isNullOrBlank()) {
                current.remove(role)
            } else {
                current[role] = modelId
            }
            prefs[Keys.SELECTED_MODELS_JSON] = json.encodeToString(current)
        }
    }

    suspend fun clearSelectedModels() {
        context.dataStore.edit { prefs ->
            prefs[Keys.SELECTED_MODELS_JSON] = "{}"
        }
    }

    suspend fun dismissAnnouncement(key: String) {
        context.dataStore.edit { prefs ->
            val current = prefs[Keys.DISMISSED_ANNOUNCEMENTS] ?: emptySet()
            val trimmed = (current + key).toList().takeLast(50).toSet()
            prefs[Keys.DISMISSED_ANNOUNCEMENTS] = trimmed
        }
    }

    suspend fun updateAutoDownloadUpdates(enabled: Boolean) {
        context.dataStore.edit { prefs ->
            prefs[Keys.AUTO_DOWNLOAD_UPDATES] = enabled
        }
    }
}
