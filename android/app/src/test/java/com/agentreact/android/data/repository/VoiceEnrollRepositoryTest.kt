package com.agentreact.android.data.repository

import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.AuthorizedHttpTransport
import java.io.IOException
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.test.runTest
import okhttp3.OkHttpClient
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test

/**
 * A3 接缝：VoiceConfigRepository 克隆音色上传（multipart）、删除与试听协议契约测试。
 */
class VoiceEnrollRepositoryTest {

    private fun createRepo(server: MockWebServer): VoiceConfigRepository {
        var prefs = AppPreferences()
        val client = OkHttpClient.Builder()
            .connectTimeout(2, TimeUnit.SECONDS)
            .readTimeout(2, TimeUnit.SECONDS)
            .writeTimeout(2, TimeUnit.SECONDS)
            .build()
        val transport = AuthorizedHttpTransport(
            baseUrlProvider = { server.url("/").toString().trimEnd('/') },
            tokenProvider = { "tok_voice" },
            refreshTokenProvider = { "" },
            onTokensRefreshed = { _, _ -> },
            httpClient = client,
            streamClient = client,
        )
        return VoiceConfigRepository(
            transport = transport,
            persistAsrId = {},
            currentPrefsProvider = { prefs },
            onLivePrefsUpdated = { fn -> prefs = fn(prefs) },
        )
    }

    @Test
    fun `enrollVoice uploads multipart form fields and audio bytes to voice enroll`() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val repo = createRepo(server)
            server.enqueue(
                MockResponse()
                    .setResponseCode(201)
                    .setBody(
                        """{"id":"vp-001","model_id":"local:cosyvoice2:u1_abc","name":"我的专属音色","status":"ready","is_local":true}""",
                    ),
            )

            val fakeWav = "RIFFxxxxWAVEfmt ".toByteArray(Charsets.US_ASCII)
            val created = repo.enrollVoice(
                name = "  我的专属音色  ",
                refText = "  今天天气不错  ",
                language = "Chinese",
                fileName = "sample.wav",
                mimeType = "audio/wav",
                bytes = fakeWav,
            )

            val req = server.takeRequest(2, TimeUnit.SECONDS)!!
            assertEquals("POST", req.method)
            assertEquals("/api/voice/enroll", req.path)
            assertEquals("Bearer tok_voice", req.getHeader("Authorization"))
            val ct = req.getHeader("Content-Type").orEmpty()
            assertTrue("Must be multipart/form-data: $ct", ct.startsWith("multipart/form-data"))

            val body = req.body.readUtf8()
            assertTrue("Must include name field: $body", body.contains("name=\"name\"") && body.contains("我的专属音色"))
            assertTrue("Must include ref_text field: $body", body.contains("name=\"ref_text\"") && body.contains("今天天气不错"))
            assertTrue("Must include language field: $body", body.contains("name=\"language\"") && body.contains("Chinese"))
            assertTrue("Must include file part: $body", body.contains("filename=\"sample.wav\"") && body.contains("RIFFxxxxWAVEfmt "))

            assertEquals("vp-001", created.id)
            assertEquals("我的专属音色", created.name)
            assertEquals("ready", created.status)
            assertTrue(created.isLocal)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun `enrollVoice surfaces backend 400 validation error when audio too short`() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val repo = createRepo(server)
            server.enqueue(
                MockResponse()
                    .setResponseCode(400)
                    .setBody("""{"error":"INVALID_AUDIO","message":"参考音频过短（当前 1.2 秒），请上传至少 3 秒的清晰人声录音"}"""),
            )

            try {
                repo.enrollVoice(
                    name = "短录音",
                    refText = "",
                    fileName = "short.wav",
                    mimeType = "audio/wav",
                    bytes = ByteArray(16),
                )
                fail("Expected IOException on 400")
            } catch (err: IOException) {
                assertTrue(err.message.orEmpty().contains("400"))
                assertTrue(err.message.orEmpty().contains("参考音频过短"))
            }
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun `deleteVoice posts trimmed voice_id to voice delete`() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val repo = createRepo(server)
            server.enqueue(
                MockResponse()
                    .setResponseCode(200)
                    .setBody("""{"ok":true,"deleted":true}"""),
            )

            val res = repo.deleteVoice("  vp-001  ")
            val req = server.takeRequest(2, TimeUnit.SECONDS)!!

            assertEquals("POST", req.method)
            assertEquals("/api/voice/delete", req.path)
            assertEquals("""{"voice_id":"vp-001"}""", req.body.readUtf8())
            assertTrue(res.ok)
            assertTrue(res.deleted)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun `fetchVoicePreview clamps speed into 0_8 to 1_4 and returns audio bytes`() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val repo = createRepo(server)
            val audioPayload = byteArrayOf(0x52, 0x49, 0x46, 0x46, 0x24, 0x00)
            server.enqueue(
                MockResponse()
                    .setResponseCode(200)
                    .addHeader("Content-Type", "audio/wav")
                    .setBody(okio.Buffer().write(audioPayload)),
            )

            val (bytes, mediaType) = repo.fetchVoicePreview(
                voiceId = "vp-001",
                systemModelId = null,
                speed = 2.5f,
                text = "  试听文本  ",
            )
            val req = server.takeRequest(2, TimeUnit.SECONDS)!!
            assertEquals("POST", req.method)
            assertEquals("/api/voice/preview", req.path)
            val body = req.body.readUtf8()
            assertTrue("speed must be clamped to 1.4: $body", body.contains(""""speed":1.4"""))
            assertTrue("text must be trimmed: $body", body.contains(""""text":"试听文本""""))
            assertEquals("audio/wav", mediaType)
            assertEquals(audioPayload.toList(), bytes.toList())
        } finally {
            server.shutdown()
        }
    }
}
