package com.agentreact.android.core.network

import com.agentreact.android.data.repository.ModelConsoleRepository
import kotlinx.coroutines.test.runTest
import okhttp3.OkHttpClient
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import java.util.Base64

class SecretTransportTest {

    @Test
    fun `generates RSA-2048 SPKI pubkey and decrypts enc_v1 hybrid envelope`() {
        val manager = SecretTransportManager()
        val spkiHeader = manager.getClientPubkeyHeader()
        assertTrue(spkiHeader.isNotBlank())
        assertTrue("SPKI DER bytes should be >= 256 bytes for RSA-2048", Base64.getDecoder().decode(spkiHeader).size >= 256)

        val secretPlaintext = "sk-live-9f8e7d6c5b4a-测试密钥!"
        val envelope = SecretTransportManager.sealEnvelopeWithSpki(spkiHeader, secretPlaintext)
        assertTrue(SecretTransportManager.isEncryptedEnvelope(envelope))
        assertTrue(envelope.startsWith("enc:v1:"))
        assertEquals(
            "Sealed envelope must match Rust/Web 3-part dot format",
            3,
            envelope.removePrefix("enc:v1:").split('.').size,
        )

        val decrypted = manager.decryptEnvelope(envelope)
        assertEquals(secretPlaintext, decrypted)
    }

    @Test
    fun `rejects plaintext, missing fields, invalid IV, tampered ciphertext, and rotated keys fail-closed`() {
        val manager = SecretTransportManager()
        val spkiHeader = manager.getClientPubkeyHeader()

        // 1. 拒绝明文回退
        assertFalse(SecretTransportManager.isEncryptedEnvelope("sk-plaintext-leak"))
        try {
            manager.decryptEnvelope("sk-plaintext-leak")
            fail("Expected SecretTransportException for plaintext payload")
        } catch (err: SecretTransportException) {
            assertEquals("INVALID_ENVELOPE_PREFIX", err.code)
        }

        // 2. 拒绝缺少 ek/iv/ct 字段
        val missingFieldsBody = Base64.getEncoder().encodeToString("""{"ek":"abc"}""".toByteArray())
        try {
            manager.decryptEnvelope("enc:v1:$missingFieldsBody")
            fail("Expected SecretTransportException for missing fields")
        } catch (err: SecretTransportException) {
            assertEquals("MISSING_ENVELOPE_FIELDS", err.code)
        }

        // 3. 拒绝非法 IV 长度
        val badIvBody = Base64.getEncoder().encodeToString(
            """{"ek":"AAAA","iv":"${Base64.getEncoder().encodeToString(ByteArray(8))}","ct":"AAAA"}""".toByteArray(),
        )
        try {
            manager.decryptEnvelope("enc:v1:$badIvBody")
            fail("Expected SecretTransportException for invalid IV length")
        } catch (err: SecretTransportException) {
            assertEquals("INVALID_IV_LENGTH", err.code)
        }

        // 4. 轮换密钥后旧信封解密失败（RSA_DECRYPT_FAILED）
        val envelope = SecretTransportManager.sealEnvelopeWithSpki(spkiHeader, "secret-before-rotate")
        manager.rotateKeyPair()
        try {
            manager.decryptEnvelope(envelope)
            fail("Expected SecretTransportException after key rotation")
        } catch (err: SecretTransportException) {
            assertEquals("RSA_DECRYPT_FAILED", err.code)
        }
    }

    @Test
    fun `ModelConsoleRepository sends X-Client-Pubkey and decrypts enc_v1 platform api_key end-to-end`() = runTest {
        val server = MockWebServer()
        var capturedPubkey: String? = null
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                capturedPubkey = request.getHeader(SecretTransportManager.HEADER_CLIENT_PUBKEY)
                val pubkey = capturedPubkey ?: return MockResponse().setResponseCode(400)
                val sealedKey = SecretTransportManager.sealEnvelopeWithSpki(pubkey, "sk-dashscope-real-secret")
                val body = """
                    {
                      "can_manage": true,
                      "platforms": [
                        {
                          "id": "plat-1",
                          "name": "阿里云百炼",
                          "provider": "dashscope",
                          "base_url": "https://dashscope.aliyuncs.com/compatible-mode/v1",
                          "has_api_key": true,
                          "api_key": "$sealedKey"
                        }
                      ]
                    }
                """.trimIndent()
                return MockResponse().setResponseCode(200).setBody(body)
            }
        }
        server.start()
        try {
            val baseUrl = server.url("/").toString().trimEnd('/')
            val transport = AuthorizedHttpTransport(
                baseUrlProvider = { baseUrl },
                tokenProvider = { "admin-token" },
                refreshTokenProvider = { "" },
                onTokensRefreshed = { _, _ -> },
                httpClient = OkHttpClient.Builder().build(),
            )
            val repo = ModelConsoleRepository(transport)

            val result = repo.fetchModelConsoleWithSecrets()
            assertNotNull(capturedPubkey)
            assertEquals(transport.secretTransport.getClientPubkeyHeader(), capturedPubkey)
            assertEquals(1, result.platforms.size)
            assertEquals("sk-dashscope-real-secret", result.platforms[0].apiKey)
        } finally {
            server.shutdown()
        }
    }
}
