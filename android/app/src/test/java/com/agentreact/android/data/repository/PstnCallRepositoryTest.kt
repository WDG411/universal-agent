package com.agentreact.android.data.repository

import com.agentreact.android.core.network.AuthorizedHttpTransport
import com.agentreact.android.core.network.PstnCallPrepareRequest
import com.agentreact.android.core.network.PstnContactSaveRequest
import com.agentreact.android.core.network.PstnPersonaSaveRequest
import com.agentreact.android.core.network.PstnTemplateSaveRequest
import java.io.IOException
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.test.runTest
import okhttp3.OkHttpClient
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test

/**
 * A4 接缝：PstnCallRepository 代打电话全链路（状态/404降级/分身/模板/通讯录/外呼/接管/耳语/转写/挂断/回放录音）契约测试。
 */
class PstnCallRepositoryTest {

    private fun createRepo(server: MockWebServer): PstnCallRepository {
        val client = OkHttpClient.Builder()
            .connectTimeout(2, TimeUnit.SECONDS)
            .readTimeout(2, TimeUnit.SECONDS)
            .writeTimeout(2, TimeUnit.SECONDS)
            .build()
        val transport = AuthorizedHttpTransport(
            baseUrlProvider = { server.url("/").toString().trimEnd('/') },
            tokenProvider = { "tok_pstn" },
            refreshTokenProvider = { "" },
            onTokensRefreshed = { _, _ -> },
            httpClient = client,
            streamClient = client,
        )
        return PstnCallRepository(transport)
    }

    @Test
    fun `fetchStatus marks featureSupported false gracefully on 404 and true on 200`() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val repo = createRepo(server)
            server.enqueue(MockResponse().setResponseCode(404).setBody("""{"error":"NOT_FOUND"}"""))
            server.enqueue(
                MockResponse().setResponseCode(200)
                    .setBody("""{"available":true,"driver":{"driver":"bluez_hfp","ready":true,"detail":"蓝牙已就绪"},"detail":"蓝牙已就绪"}"""),
            )

            val degraded = repo.fetchStatus()
            assertFalse(degraded.available)
            assertFalse(degraded.featureSupported)

            val ok = repo.fetchStatus()
            assertTrue(ok.available)
            assertTrue(ok.featureSupported)
            assertEquals("bluez_hfp", ok.driver?.driver)
            assertTrue(ok.driver?.ready == true)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun `outbound call lifecycle prepare, start, takeover, whisper, transcribe, hangup hits exact endpoints`() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val repo = createRepo(server)
            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """{"proposal_id":"prop_1","phone_number":"13800138000","contact_name":"张三","objective":"确认预约","opening_line":"您好张三"}""",
                ),
            )
            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """{"call_id":"call_1","thread_id":"th_1","room_name":"room_pstn_1","livekit_url":"wss://lk.test","token":"jwt_1","identity":"monitor_1"}""",
                ),
            )
            server.enqueue(MockResponse().setResponseCode(204))
            server.enqueue(MockResponse().setResponseCode(204))
            server.enqueue(
                MockResponse().setResponseCode(200).setBody("""{"text":"麻烦把时间改到明天下午"}"""),
            )
            server.enqueue(MockResponse().setResponseCode(204))

            val proposal = repo.prepareCall(
                PstnCallPrepareRequest(
                    phoneNumber = "13800138000",
                    contactName = "张三",
                    objective = "确认预约",
                ),
            )
            assertEquals("prop_1", proposal.proposalId)

            val started = repo.startCall(proposalId = "prop_1", objectiveOverride = "改期确认")
            assertEquals("call_1", started.callId)

            repo.setTakeover(callId = "call_1", active = true, releaseSco = true)
            repo.sendWhisper(callId = "call_1", text = "告诉他明天三点", speakNow = true)
            val transcribed = repo.transcribePcm16k("AAAA")
            assertEquals("麻烦把时间改到明天下午", transcribed.text)
            repo.hangupCall("call_1")

            assertEquals("/api/pstn/calls/prepare", server.takeRequest(2, TimeUnit.SECONDS)!!.path)
            val startReq = server.takeRequest(2, TimeUnit.SECONDS)!!
            assertEquals("/api/pstn/calls/start", startReq.path)
            assertTrue(startReq.body.readUtf8().contains(""""proposal_id":"prop_1""""))

            val takeoverReq = server.takeRequest(2, TimeUnit.SECONDS)!!
            assertEquals("/api/pstn/calls/takeover", takeoverReq.path)
            val takeoverBody = takeoverReq.body.readUtf8()
            assertTrue(takeoverBody.contains(""""active":true"""))
            assertTrue(takeoverBody.contains(""""release_sco":true"""))

            val whisperReq = server.takeRequest(2, TimeUnit.SECONDS)!!
            assertEquals("/api/pstn/calls/whisper", whisperReq.path)
            assertTrue(whisperReq.body.readUtf8().contains(""""speak_now":true"""))

            val transcribeReq = server.takeRequest(2, TimeUnit.SECONDS)!!
            assertEquals("/api/voice/transcribe", transcribeReq.path)

            val hangupReq = server.takeRequest(2, TimeUnit.SECONDS)!!
            assertEquals("/api/pstn/calls/hangup", hangupReq.path)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun `personas, templates, contacts CRUD and error message extraction work as expected`() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val repo = createRepo(server)
            server.enqueue(
                MockResponse().setResponseCode(200).setBody("""{"id":"per_1","name":"助理分身","self_name":"小王"}"""),
            )
            server.enqueue(
                MockResponse().setResponseCode(200).setBody("""{"id":"tpl_1","name":"快递改派","objective":"改派地址"}"""),
            )
            server.enqueue(
                MockResponse().setResponseCode(200).setBody("""{"id":"ct_1","name":"李四","phone_number":"13900139000"}"""),
            )
            server.enqueue(
                MockResponse().setResponseCode(400).setBody("""{"error":"INVALID_PHONE","message":"手机号格式不正确"}"""),
            )
            server.enqueue(MockResponse().setResponseCode(404))

            val p = repo.savePersona(PstnPersonaSaveRequest(name = "助理分身", selfName = "小王"))
            assertEquals("per_1", p.id)

            val t = repo.saveTemplate(
                PstnTemplateSaveRequest(title = "快递改派", objectiveTemplate = "改派地址"),
            )
            assertEquals("tpl_1", t.id)

            val c = repo.saveContact(
                PstnContactSaveRequest(displayName = "李四", phoneNumber = "13900139000"),
            )
            assertEquals("ct_1", c.id)

            try {
                repo.prepareCall(PstnCallPrepareRequest(phoneNumber = "bad", objective = "test"))
                fail("Expected IOException")
            } catch (err: IOException) {
                assertEquals("手机号格式不正确", err.message)
            }

            assertNull(repo.fetchCallByThread("missing-thread"))
        } finally {
            server.shutdown()
        }
    }
}
