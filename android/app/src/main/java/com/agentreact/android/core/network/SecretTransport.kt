package com.agentreact.android.core.network

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonPrimitive
import java.security.KeyFactory
import java.security.KeyPair
import java.security.KeyPairGenerator
import java.security.SecureRandom
import java.security.spec.MGF1ParameterSpec
import java.security.spec.X509EncodedKeySpec
import java.util.Base64
import javax.crypto.Cipher
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.OAEPParameterSpec
import javax.crypto.spec.PSource
import javax.crypto.spec.SecretKeySpec

/**
 * 敏感凭据加密传输异常（严格 Fail-Closed，绝不明文回退）。
 */
class SecretTransportException(
    val code: String,
    message: String,
    cause: Throwable? = null,
) : IllegalStateException(message, cause)

/**
 * SEC-02 混合信封加密传输管理器：
 * - 生成并缓存 RSA-2048 密钥对，通过 `X-Client-Pubkey` 请求头上报 Base64 编码的 SPKI 公钥；
 * - 按 RSA-OAEP-2048/SHA-256（MGF1-SHA256）+ AES-256-GCM 解密 `enc:v1:...` 混合信封；
 * - 严格 Fail-Closed：任何缺少 `enc:v1:` 前缀、格式损坏或鉴权标签失败的载荷均直接抛错，拒绝明文回退。
 */
class SecretTransportManager(
    private val json: Json = Json { ignoreUnknownKeys = true },
) {
    companion object {
        const val HEADER_CLIENT_PUBKEY = "X-Client-Pubkey"
        const val ENVELOPE_PREFIX = "enc:v1:"
        private const val RSA_KEY_BITS = 2048
        private const val AES_KEY_BYTES = 32
        private const val AES_GCM_IV_BYTES = 12
        private const val AES_GCM_TAG_BITS = 128

        private fun oaepSha256Spec(): OAEPParameterSpec = OAEPParameterSpec(
            "SHA-256",
            "MGF1",
            MGF1ParameterSpec.SHA256,
            PSource.PSpecified.DEFAULT,
        )

        fun isEncryptedEnvelope(value: String?): Boolean =
            value != null && value.startsWith(ENVELOPE_PREFIX)

        /**
         * 使用给定的 Base64 SPKI 公钥将明文封装为 `enc:v1:` 混合信封（用于端到端联调与单元测试）。
         */
        fun sealEnvelopeWithSpki(
            spkiBase64: String,
            plaintext: String,
            random: SecureRandom = SecureRandom(),
        ): String {
            val spkiBytes = decodeBase64Strict(spkiBase64)
            val publicKey = try {
                KeyFactory.getInstance("RSA").generatePublic(X509EncodedKeySpec(spkiBytes))
            } catch (err: Exception) {
                throw SecretTransportException("INVALID_PUBLIC_KEY", "无效的 SPKI RSA 公钥", err)
            }

            val dek = ByteArray(AES_KEY_BYTES).also { random.nextBytes(it) }
            val iv = ByteArray(AES_GCM_IV_BYTES).also { random.nextBytes(it) }

            val aesCipher = Cipher.getInstance("AES/GCM/NoPadding")
            aesCipher.init(
                Cipher.ENCRYPT_MODE,
                SecretKeySpec(dek, "AES"),
                GCMParameterSpec(AES_GCM_TAG_BITS, iv),
            )
            val cipherBytes = aesCipher.doFinal(plaintext.toByteArray(Charsets.UTF_8))

            val rsaCipher = Cipher.getInstance("RSA/ECB/OAEPPadding")
            rsaCipher.init(Cipher.ENCRYPT_MODE, publicKey, oaepSha256Spec())
            val encryptedDek = rsaCipher.doFinal(dek)

            val encoder = Base64.getEncoder()
            return "$ENVELOPE_PREFIX${encoder.encodeToString(encryptedDek)}.${encoder.encodeToString(iv)}.${encoder.encodeToString(cipherBytes)}"
        }

        private fun decodeBase64Strict(encoded: String): ByteArray {
            val normalized = encoded.trim()
            if (normalized.isEmpty()) {
                throw SecretTransportException("INVALID_BASE64", "空 Base64 数据")
            }
            return try {
                Base64.getDecoder().decode(normalized)
            } catch (err: IllegalArgumentException) {
                throw SecretTransportException("INVALID_BASE64", "Base64 解码失败", err)
            }
        }
    }

    private val lock = Any()
    private var keyPair: KeyPair? = null
    private var cachedSpkiHeader: String? = null

    fun ensureKeyPair(): KeyPair = synchronized(lock) {
        keyPair ?: KeyPairGenerator.getInstance("RSA").apply {
            initialize(RSA_KEY_BITS)
        }.generateKeyPair().also {
            keyPair = it
            cachedSpkiHeader = Base64.getEncoder().encodeToString(it.public.encoded)
        }
    }

    fun getClientPubkeyHeader(): String = synchronized(lock) {
        cachedSpkiHeader ?: run {
            val pair = ensureKeyPair()
            Base64.getEncoder().encodeToString(pair.public.encoded).also {
                cachedSpkiHeader = it
            }
        }
    }

    fun rotateKeyPair() = synchronized(lock) {
        keyPair = null
        cachedSpkiHeader = null
    }

    /**
     * 严格 Fail-Closed 解密 `enc:v1:...` 混合信封。
     * 兼容标准三段点分格式 `enc:v1:<b64(ek)>.<b64(iv)>.<b64(ct)>`（Rust 网关与 Web 前端现役格式）
     * 以及历史 Base64-JSON 格式 `enc:v1:<base64({"ek","iv","ct"})>`。
     */
    fun decryptEnvelope(envelope: String): String {
        if (!envelope.startsWith(ENVELOPE_PREFIX)) {
            throw SecretTransportException(
                code = "INVALID_ENVELOPE_PREFIX",
                message = "凭据密文缺少 enc:v1: 前缀，拒绝明文回退",
            )
        }
        val encodedBody = envelope.removePrefix(ENVELOPE_PREFIX)
        val (ek, iv, ct) = if (encodedBody.contains('.')) {
            val parts = encodedBody.split('.')
            if (parts.size != 3 || parts.any { it.isBlank() }) {
                throw SecretTransportException("MISSING_ENVELOPE_FIELDS", "信封三段格式异常，缺少 ek/iv/ct")
            }
            Triple(parts[0], parts[1], parts[2])
        } else {
            val bodyBytes = decodeBase64Strict(encodedBody)
            val bodyText = bodyBytes.toString(Charsets.UTF_8)

            val obj = try {
                json.decodeFromString<JsonObject>(bodyText)
            } catch (err: Exception) {
                throw SecretTransportException("INVALID_ENVELOPE_JSON", "信封载荷 JSON 解析失败", err)
            }

            val ekVal = obj["ek"]?.jsonPrimitive?.contentOrNull
            val ivVal = obj["iv"]?.jsonPrimitive?.contentOrNull
            val ctVal = obj["ct"]?.jsonPrimitive?.contentOrNull
            if (ekVal.isNullOrBlank() || ivVal.isNullOrBlank() || ctVal.isNullOrBlank()) {
                throw SecretTransportException("MISSING_ENVELOPE_FIELDS", "信封缺少 ek/iv/ct 字段")
            }
            Triple(ekVal, ivVal, ctVal)
        }

        val encryptedDek = decodeBase64Strict(ek)
        val ivBytes = decodeBase64Strict(iv)
        val cipherBytes = decodeBase64Strict(ct)

        if (ivBytes.size != AES_GCM_IV_BYTES) {
            throw SecretTransportException("INVALID_IV_LENGTH", "AES-GCM IV 长度必须为 12 字节")
        }

        val pair = ensureKeyPair()
        val rawDek = try {
            val rsaCipher = Cipher.getInstance("RSA/ECB/OAEPPadding")
            rsaCipher.init(Cipher.DECRYPT_MODE, pair.private, oaepSha256Spec())
            rsaCipher.doFinal(encryptedDek)
        } catch (err: Exception) {
            throw SecretTransportException("RSA_DECRYPT_FAILED", "RSA-OAEP 解密会话密钥失败", err)
        }

        if (rawDek.size != AES_KEY_BYTES) {
            throw SecretTransportException("INVALID_DEK_LENGTH", "会话密钥长度必须为 256 位")
        }

        val plainBytes = try {
            val aesCipher = Cipher.getInstance("AES/GCM/NoPadding")
            aesCipher.init(
                Cipher.DECRYPT_MODE,
                SecretKeySpec(rawDek, "AES"),
                GCMParameterSpec(AES_GCM_TAG_BITS, ivBytes),
            )
            aesCipher.doFinal(cipherBytes)
        } catch (err: Exception) {
            throw SecretTransportException("AES_DECRYPT_FAILED", "AES-256-GCM 解密或完整性校验失败", err)
        }

        return plainBytes.toString(Charsets.UTF_8)
    }
}
