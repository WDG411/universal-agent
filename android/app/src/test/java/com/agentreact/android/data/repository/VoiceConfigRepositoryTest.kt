package com.agentreact.android.data.repository

import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.AuthorizedHttpTransport
import com.agentreact.android.core.network.VoiceConfiguration
import com.agentreact.android.core.network.VoiceModelOption
import com.agentreact.android.core.network.VoiceProfile
import java.io.IOException
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.test.runTest
import okhttp3.OkHttpClient
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test

class VoiceConfigRepositoryTest {

    private val sampleConfig = VoiceConfiguration(
        asrModels = listOf(
            VoiceModelOption(id = "local:sensevoice-small", label = "SenseVoice"),
            VoiceModelOption(id = "cloud:whisper", label = "Whisper"),
        ),
        systemVoices = listOf(
            VoiceModelOption(id = "local:edge-tts:zh-CN-XiaoxiaoNeural", label = "晓晓"),
            VoiceModelOption(id = "local:edge-tts:zh-CN-YunxiNeural", label = "云希"),
        ),
        voices = listOf(
            VoiceProfile(id = "custom-ready", modelId = "qwen3-tts", name = "我的音色", status = "ready", isLocal = true),
            VoiceProfile(id = "custom-pending", modelId = "qwen3-tts", name = "克隆中音色", status = "pending", isLocal = true),
        ),
    )

    @Test
    fun `valid system and custom ready voices pass validation with null reason`() {
        val sysPrefs = AppPreferences(
            selectedAsrId = "local:sensevoice-small",
            selectedVoiceId = "local:edge-tts:zh-CN-XiaoxiaoNeural",
            selectedVoiceIsSystem = true,
        )
        val sysValidation = VoiceConfigRepository.validateSelection(sampleConfig, sysPrefs)
        assertNull(sysValidation.reconciledAsrId)
        assertNull(sysValidation.selectedVoiceUnavailableReason)

        val customPrefs = AppPreferences(
            selectedAsrId = "local:sensevoice-small",
            selectedVoiceId = "custom-ready",
            selectedVoiceIsSystem = false,
        )
        val customValidation = VoiceConfigRepository.validateSelection(sampleConfig, customPrefs)
        assertNull(customValidation.reconciledAsrId)
        assertNull(customValidation.selectedVoiceUnavailableReason)
    }

    @Test
    fun `pending or missing custom voice returns unavailable reason without mutating preferences`() {
        val pendingPrefs = AppPreferences(
            selectedAsrId = "local:sensevoice-small",
            selectedVoiceId = "custom-pending",
            selectedVoiceIsSystem = false,
        )
        val pendingValidation = VoiceConfigRepository.validateSelection(sampleConfig, pendingPrefs)
        assertNotNull(pendingValidation.selectedVoiceUnavailableReason)
        assertTrue(pendingValidation.selectedVoiceUnavailableReason!!.contains("克隆中音色"))
        assertTrue(pendingValidation.selectedVoiceUnavailableReason!!.contains("pending"))
        // 绝不静默改写偏好对象
        assertEquals("custom-pending", pendingPrefs.selectedVoiceId)
        assertEquals(false, pendingPrefs.selectedVoiceIsSystem)

        val missingPrefs = AppPreferences(
            selectedAsrId = "unknown-asr",
            selectedVoiceId = "deleted-voice",
            selectedVoiceIsSystem = false,
        )
        val missingValidation = VoiceConfigRepository.validateSelection(sampleConfig, missingPrefs)
        assertEquals("local:sensevoice-small", missingValidation.reconciledAsrId)
        assertNotNull(missingValidation.selectedVoiceUnavailableReason)
        assertEquals("deleted-voice", missingPrefs.selectedVoiceId)
        assertEquals(false, missingPrefs.selectedVoiceIsSystem)
    }

    @Test
    fun `missing system voice returns unavailable reason`() {
        val prefs = AppPreferences(
            selectedAsrId = "local:sensevoice-small",
            selectedVoiceId = "local:edge-tts:removed-voice",
            selectedVoiceIsSystem = true,
        )
        val reason = VoiceConfigRepository.validateSelectedVoice(sampleConfig, prefs)
        assertNotNull(reason)
        assertTrue(reason!!.contains("系统音色"))
    }

    private fun createRepo(
        server: MockWebServer,
        initialPrefs: AppPreferences = AppPreferences(),
        persistedAsrIds: MutableList<String> = mutableListOf(),
    ): Pair<VoiceConfigRepository, () -> AppPreferences> {
        var livePrefs = initialPrefs
        val client = OkHttpClient.Builder()
            .connectTimeout(2, TimeUnit.SECONDS)
            .readTimeout(2, TimeUnit.SECONDS)
            .writeTimeout(2, TimeUnit.SECONDS)
            .build()
        val transport = AuthorizedHttpTransport(
            baseUrlProvider = { server.url("/").toString().trimEnd('/') },
            tokenProvider = { "test-access-token" },
            refreshTokenProvider = { "" },
            onTokensRefreshed = { _, _ -> },
            httpClient = client,
            streamClient = client,
        )
        val repo = VoiceConfigRepository(
            transport = transport,
            persistAsrId = { asrId -> persistedAsrIds.add(asrId) },
            currentPrefsProvider = { livePrefs },
            onLivePrefsUpdated = { reducer -> livePrefs = reducer(livePrefs) },
        )
        return repo to { livePrefs }
    }

    @Test
    fun `enrollVoice posts trimmed multipart fields with fallback language and wav mime`() = runTest {
        val server = MockWebServer()
        server.enqueue(
            MockResponse()
                .setResponseCode(201)
                .setHeader("Content-Type", "application/json")
                .setBody(
                    """{"id":"vp-101","model_id":"local:cosyvoice2:u1_abc","name":"我的克隆","status":"ready","is_local":true}""",
                ),
        )
        server.start()
        try {
            val (repo, _) = createRepo(server)
            val created = repo.enrollVoice(
                name = "  我的克隆  ",
                refText = "  这是一段参考文本  ",
                language = "   ",
                fileName = "sample.m4a",
                mimeType = "not-a-valid-mime",
                bytes = "FAKE_AUDIO_BYTES".toByteArray(),
            )
            assertEquals("vp-101", created.id)
            assertEquals("local:cosyvoice2:u1_abc", created.modelId)
            assertEquals("我的克隆", created.name)
            assertEquals("ready", created.status)
            assertTrue(created.isLocal)

            val recorded = server.takeRequest(2, TimeUnit.SECONDS)
            assertNotNull(recorded)
            assertEquals("POST", recorded!!.method)
            assertEquals("/api/voice/enroll", recorded.path)
            assertEquals("Bearer test-access-token", recorded.getHeader("Authorization"))
            val bodyText = recorded.body.readUtf8()
            val hasField = { fieldName: String, expectedVal: String ->
                Regex("""name="${Regex.escape(fieldName)}"(?:\r\n[^\r\n]+)*\r\n\r\n${Regex.escape(expectedVal)}\r\n""")
                    .containsMatchIn(bodyText)
            }
            assertTrue("Expected trimmed name part in multipart body:\n$bodyText", hasField("name", "我的克隆"))
            assertTrue("Expected trimmed ref_text part in multipart body:\n$bodyText", hasField("ref_text", "这是一段参考文本"))
            assertTrue("Expected fallback Chinese language part in multipart body:\n$bodyText", hasField("language", "Chinese"))
            assertTrue(bodyText.contains("filename=\"sample.m4a\""))
            assertTrue(bodyText.contains("Content-Type: audio/wav"))
            assertTrue(bodyText.contains("FAKE_AUDIO_BYTES"))
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun `deleteVoice sends trimmed voice_id JSON and propagates server errors`() = runTest {
        val server = MockWebServer()
        server.enqueue(
            MockResponse()
                .setResponseCode(200)
                .setHeader("Content-Type", "application/json")
                .setBody("""{"ok":true,"deleted":true}"""),
        )
        server.enqueue(
            MockResponse()
                .setResponseCode(400)
                .setHeader("Content-Type", "application/json")
                .setBody("""{"detail":"音色不存在或无权删除"}"""),
        )
        server.start()
        try {
            val (repo, _) = createRepo(server)
            val res = repo.deleteVoice("  vp-101  ")
            assertTrue(res.ok)
            assertTrue(res.deleted)

            val req1 = server.takeRequest(2, TimeUnit.SECONDS)!!
            assertEquals("POST", req1.method)
            assertEquals("/api/voice/delete", req1.path)
            assertEquals("""{"voice_id":"vp-101"}""", req1.body.readUtf8())

            try {
                repo.deleteVoice("vp-missing")
                fail("Expected HTTP 400 to throw IOException")
            } catch (err: IOException) {
                assertTrue(err.message.orEmpty().contains("音色不存在"))
            }
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun `fetchAndReconcileVoiceConfig persists reconciled ASR without mutating unavailable voice`() = runTest {
        val server = MockWebServer()
        server.enqueue(
            MockResponse()
                .setResponseCode(200)
                .setHeader("Content-Type", "application/json")
                .setBody(
                    """{
                        "asr_models":[{"id":"local:sensevoice-small","label":"SenseVoice"}],
                        "system_voices":[{"id":"local:edge-tts:zh-CN-XiaoxiaoNeural","label":"晓晓"}],
                        "voices":[]
                    }""",
                ),
        )
        server.start()
        try {
            val persisted = mutableListOf<String>()
            val (repo, getLivePrefs) = createRepo(
                server = server,
                initialPrefs = AppPreferences(
                    selectedAsrId = "deleted-asr",
                    selectedVoiceId = "vp-deleted",
                    selectedVoiceIsSystem = false,
                ),
                persistedAsrIds = persisted,
            )
            val reconciled = repo.fetchAndReconcileVoiceConfig()
            assertEquals(listOf("local:sensevoice-small"), persisted)
            assertEquals("local:sensevoice-small", getLivePrefs().selectedAsrId)
            assertEquals("vp-deleted", getLivePrefs().selectedVoiceId)
            assertFalse(getLivePrefs().selectedVoiceIsSystem)
            assertNotNull(reconciled.selectedVoiceUnavailableReason)
        } finally {
            server.shutdown()
        }
    }
}
