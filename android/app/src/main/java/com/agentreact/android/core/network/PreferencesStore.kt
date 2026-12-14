package com.agentreact.android.core.network

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyPermanentlyInvalidatedException
import android.security.keystore.KeyProperties
import android.util.Base64
import android.util.Log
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
import java.security.InvalidKeyException
import java.security.KeyStore
import java.security.UnrecoverableKeyException
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

private val Context.dataStore: DataStore<Preferences> by preferencesDataStore(name = "agent_voice_prefs")

private const val DEFAULT_SERVER_URL = "https://agent.wdg.ccwu.cc"
const val DEFAULT_ASR_MODEL_ID = "local:sensevoice-small"
const val DEFAULT_SYSTEM_VOICE_ID = "local:edge-tts:zh-CN-XiaoxiaoNeural"

enum class ThemeMode { SYSTEM, LIGHT, DARK }

enum class ServerAsrMode(val wireValue: String) {
    DUAL("dual"),
    SENSEVOICE("sensevoice"),
    ZIPFORMER("zipformer"),
    ;

    companion object {
        fun fromWire(raw: String?): ServerAsrMode = when (raw?.trim()?.lowercase()) {
            "sensevoice" -> SENSEVOICE
            "zipformer", "streaming", "paraformer" -> ZIPFORMER
            else -> DUAL
        }
    }
}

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
    val serverAsrMode: ServerAsrMode = ServerAsrMode.DUAL,
)

/**
 * 基于 Android Keystore（AES-256-GCM）的本地令牌加解密工具。
 * 密文统一带 `ks:v1:` 前缀；不接受或回退明文；进程内缓存 SecretKey 避免频繁 Keystore IPC。
 */
private object TokenCipher {
    private const val TAG = "TokenCipher"
    private const val KEYSTORE_PROVIDER = "AndroidKeyStore"
    private const val KEY_ALIAS = "agent_react_token_aes_v1"
    private const val TRANSFORMATION = "AES/GCM/NoPadding"
    private const val PREFIX = "ks:v1:"
    private const val IV_LENGTH_BYTES = 12
    private const val TAG_LENGTH_BITS = 128

    @Volatile
    private var cachedKey: SecretKey? = null

    private fun getOrCreateKey(forceRegenerate: Boolean = false): SecretKey {
        if (!forceRegenerate) {
            cachedKey?.let { return it }
        }
        synchronized(this) {
            if (!forceRegenerate) {
                cachedKey?.let { return it }
            }
            val keyStore = KeyStore.getInstance(KEYSTORE_PROVIDER).apply { load(null) }
            if (forceRegenerate) {
                cachedKey = null
                runCatching {
                    if (keyStore.containsAlias(KEY_ALIAS)) {
                        keyStore.deleteEntry(KEY_ALIAS)
                    }
                }
            } else {
                val existing = keyStore.getKey(KEY_ALIAS, null) as? SecretKey
                if (existing != null) {
                    cachedKey = existing
                    return existing
                }
            }

            val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, KEYSTORE_PROVIDER)
            val spec = KeyGenParameterSpec.Builder(
                KEY_ALIAS,
                KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
            )
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build()
            generator.init(spec)
            return generator.generateKey().also { cachedKey = it }
        }
    }

    private fun encryptWithKey(plain: String, key: SecretKey): String {
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.ENCRYPT_MODE, key)
        val iv = cipher.iv
        val encrypted = cipher.doFinal(plain.toByteArray(Charsets.UTF_8))
        val combined = ByteArray(iv.size + encrypted.size)
        System.arraycopy(iv, 0, combined, 0, iv.size)
        System.arraycopy(encrypted, 0, combined, iv.size, encrypted.size)
        return PREFIX + Base64.encodeToString(combined, Base64.NO_WRAP)
    }

    private fun isKeyInvalidationError(err: Throwable): Boolean =
        err is KeyPermanentlyInvalidatedException ||
            err is InvalidKeyException ||
            err is UnrecoverableKeyException ||
            err.cause?.let(::isKeyInvalidationError) == true

    /**
     * 加密明文令牌；空字符串返回 `""`；若 Keystore 密钥失效则清缓存并重建别名重试一次；
     * 仍失败时返回 `null`，避免调用方将已保存的令牌静默覆盖为空字符串。
     */
    fun encrypt(plain: String): String? {
        if (plain.isBlank()) return ""
        val firstAttempt = runCatching {
            encryptWithKey(plain, getOrCreateKey(forceRegenerate = false))
        }
        firstAttempt.getOrNull()?.let { return it }

        val err = firstAttempt.exceptionOrNull()
        cachedKey = null
        if (err != null && isKeyInvalidationError(err)) {
            Log.w(TAG, "Keystore key invalidated during encrypt; regenerating alias once", err)
            return runCatching {
                encryptWithKey(plain, getOrCreateKey(forceRegenerate = true))
            }.onFailure { retryErr ->
                cachedKey = null
                Log.e(TAG, "Token encryption failed after key regeneration", retryErr)
            }.getOrNull()
        }

        Log.e(TAG, "Token encryption failed; preserving existing stored tokens", err)
        return null
    }

    fun decrypt(stored: String): String {
        if (stored.isBlank() || !stored.startsWith(PREFIX)) return ""
        return runCatching {
            val combined = Base64.decode(stored.removePrefix(PREFIX), Base64.NO_WRAP)
            if (combined.size <= IV_LENGTH_BYTES) return ""
            val iv = combined.copyOfRange(0, IV_LENGTH_BYTES)
            val ciphertext = combined.copyOfRange(IV_LENGTH_BYTES, combined.size)
            val cipher = Cipher.getInstance(TRANSFORMATION)
            cipher.init(Cipher.DECRYPT_MODE, getOrCreateKey(), GCMParameterSpec(TAG_LENGTH_BITS, iv))
            String(cipher.doFinal(ciphertext), Charsets.UTF_8)
        }.onFailure { err ->
            if (isKeyInvalidationError(err)) {
                cachedKey = null
            }
        }.getOrDefault("")
    }
}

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
        val SERVER_ASR_MODE = stringPreferencesKey("server_asr_mode")
    }

    val preferences: Flow<AppPreferences> = context.dataStore.data.map { prefs ->
        val rawUrl = prefs[Keys.SERVER_URL]?.trim()?.trimEnd('/')
        val normalizedUrl = if (rawUrl.isNullOrBlank()) DEFAULT_SERVER_URL else rawUrl
        val rawAsr = prefs[Keys.SELECTED_ASR_ID]?.takeIf { it.isNotBlank() }
        val normalizedAsr = if (rawAsr == null || rawAsr == "local:sherpa-streaming-zipformer") DEFAULT_ASR_MODEL_ID else rawAsr
        val normalizedVoice = prefs[Keys.SELECTED_VOICE_ID]?.takeIf { it.isNotBlank() } ?: DEFAULT_SYSTEM_VOICE_ID
        val decodedModels = prefs[Keys.SELECTED_MODELS_JSON]
            ?.takeIf { it.isNotBlank() }
            ?.let { raw -> runCatching { json.decodeFromString<Map<String, String>>(raw) }.getOrNull() }
            ?: emptyMap()
        AppPreferences(
            serverUrl = normalizedUrl,
            accessToken = TokenCipher.decrypt(prefs[Keys.ACCESS_TOKEN] ?: ""),
            refreshToken = TokenCipher.decrypt(prefs[Keys.REFRESH_TOKEN] ?: ""),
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
            serverAsrMode = ServerAsrMode.fromWire(prefs[Keys.SERVER_ASR_MODE]),
        )
    }

    suspend fun updateServerUrl(url: String) {
        context.dataStore.edit { it[Keys.SERVER_URL] = url.trim().trimEnd('/') }
    }

    suspend fun saveSession(token: String, username: String, refreshToken: String = "") {
        val encryptedAccess = TokenCipher.encrypt(token)
        val encryptedRefresh = TokenCipher.encrypt(refreshToken)
        context.dataStore.edit {
            if (encryptedAccess != null) {
                it[Keys.ACCESS_TOKEN] = encryptedAccess
            }
            if (encryptedRefresh != null) {
                it[Keys.REFRESH_TOKEN] = encryptedRefresh
            }
            it[Keys.USERNAME] = username
        }
    }

    suspend fun updateTokens(accessToken: String, refreshToken: String) {
        val encryptedAccess = TokenCipher.encrypt(accessToken)
        val encryptedRefresh = if (refreshToken.isNotBlank()) TokenCipher.encrypt(refreshToken) else null
        if (encryptedAccess == null && encryptedRefresh == null) return
        context.dataStore.edit {
            if (encryptedAccess != null) {
                it[Keys.ACCESS_TOKEN] = encryptedAccess
            }
            if (encryptedRefresh != null) {
                it[Keys.REFRESH_TOKEN] = encryptedRefresh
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

    suspend fun clearMountedKnowledgeBases() {
        context.dataStore.edit { prefs ->
            prefs[Keys.MOUNTED_KB_IDS] = emptySet()
        }
    }

    suspend fun pruneMountedKnowledgeBases(validIds: Set<String>) {
        context.dataStore.edit { prefs ->
            val current = prefs[Keys.MOUNTED_KB_IDS] ?: return@edit
            val filtered = current.filterTo(LinkedHashSet()) { it in validIds }
            if (filtered.size != current.size) {
                prefs[Keys.MOUNTED_KB_IDS] = filtered
            }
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

    suspend fun pruneSelectedModels(validModelsByRole: Map<String, Set<String>>) {
        context.dataStore.edit { prefs ->
            val raw = prefs[Keys.SELECTED_MODELS_JSON]?.takeIf { it.isNotBlank() } ?: return@edit
            val current = runCatching { json.decodeFromString<Map<String, String>>(raw) }.getOrNull()
                ?: return@edit
            val filtered = current.filter { (role, modelId) ->
                val allowed = validModelsByRole[role]
                allowed != null && modelId in allowed
            }
            if (filtered.size != current.size) {
                prefs[Keys.SELECTED_MODELS_JSON] = json.encodeToString(filtered)
            }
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

    suspend fun updateServerAsrMode(mode: ServerAsrMode) {
        context.dataStore.edit { it[Keys.SERVER_ASR_MODE] = mode.wireValue }
    }
}
