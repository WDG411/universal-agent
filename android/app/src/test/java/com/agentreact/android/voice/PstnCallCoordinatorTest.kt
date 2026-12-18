package com.agentreact.android.voice

import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.AuthorizedHttpTransport
import com.agentreact.android.data.repository.PstnCallRepository
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.Dispatchers
import okhttp3.OkHttpClient
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * A4 接缝：PstnCallCoordinator 外呼确认单 -> 启动三方旁听 -> 人工接管 -> 耳语提词 -> 挂断归档行为测试。
 */
class PstnCallCoordinatorTest {

    private class FakeObserverTransport : PstnObserverTransport {
        var connectedUrl: String? = null
        var connectedToken: String? = null
        var lastMonitorAudio: Boolean? = null
        val takeovers = mutableListOf<Pair<Boolean, Boolean>>()
        val whispers = mutableListOf<Pair<String, Boolean>>()
        val hangups = mutableListOf<String>()
        var closedCount = 0
        var eventSink: ((PstnObserverEvent) -> Unit)? = null

        override fun connect(
            livekitUrl: String,
            token: String,
            driverKind: String,
            initialListenAudio: Boolean,
            onEvent: (PstnObserverEvent) -> Unit,
        ) {
            connectedUrl = livekitUrl
            connectedToken = token
            lastMonitorAudio = initialListenAudio
            eventSink = onEvent
        }

        override fun sendTakeover(active: Boolean, releaseSco: Boolean) {
            takeovers.add(active to releaseSco)
        }

        override fun sendWhisper(text: String, speakNow: Boolean) {
            whispers.add(text to speakNow)
        }

        override fun sendHangup(reason: String) {
            hangups.add(reason)
        }

        override fun setMonitorAudioEnabled(enabled: Boolean) {
            lastMonitorAudio = enabled
        }

        override fun setTakeoverAudioActive(active: Boolean) {}

        override fun close() {
            closedCount += 1
        }
    }

    private fun waitUntil(timeoutMs: Long = 3000L, predicate: () -> Boolean) {
        val deadline = System.currentTimeMillis() + timeoutMs
        while (!predicate() && System.currentTimeMillis() < deadline) {
            Thread.sleep(20)
        }
    }

    @Test
    fun `prepare, confirmAndStartCall, toggleHumanTakeover, sendWhisper, and hangUpCall drive full PSTN lifecycle and archive`() {
        val server = MockWebServer()
        var whisperHttpCalls = 0
        var hangupHttpCalls = 0
        val archivedThreads = mutableListOf<String?>()
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                return when (request.path) {
                    "/api/pstn/calls/prepare" -> MockResponse().setResponseCode(200).setBody(
                        """{"proposal_id":"prop_99","phone_number":"13800138000","contact_name":"张三","objective":"确认发货","opening_line":"您好张三"}""",
                    )
                    "/api/pstn/calls/start" -> MockResponse().setResponseCode(200).setBody(
                        """{"call_id":"call_99","thread_id":"th_pstn_99","room_name":"room_99","livekit_url":"wss://lk.local","token":"jwt_obs","identity":"obs_1","phone_number":"13800138000","contact_name":"张三","objective":"确认发货","opening_line":"您好张三","driver":"bluez_hfp"}""",
                    )
                    "/api/pstn/calls/whisper" -> {
                        whisperHttpCalls += 1
                        MockResponse().setResponseCode(204)
                    }
                    "/api/pstn/calls/takeover" -> MockResponse().setResponseCode(204)
                    "/api/pstn/calls/hangup" -> {
                        hangupHttpCalls += 1
                        MockResponse().setResponseCode(204)
                    }
                    else -> MockResponse().setResponseCode(404)
                }
            }
        }
        server.start()
        val observer = FakeObserverTransport()
        val client = OkHttpClient.Builder()
            .connectTimeout(2, TimeUnit.SECONDS)
            .readTimeout(2, TimeUnit.SECONDS)
            .writeTimeout(2, TimeUnit.SECONDS)
            .build()
        val transport = AuthorizedHttpTransport(
            baseUrlProvider = { server.url("/").toString().trimEnd('/') },
            tokenProvider = { "tok_pstn_coord" },
            refreshTokenProvider = { "" },
            onTokensRefreshed = { _, _ -> },
            httpClient = client,
            streamClient = client,
        )
        val coordinator = PstnCallCoordinator(
            repository = PstnCallRepository(transport),
            observerTransport = observer,
            prefsProvider = { AppPreferences(selectedVoiceId = "local:cosyvoice2:my_voice", speechSpeed = 1.0f) },
            onCallArchived = { tid -> archivedThreads.add(tid) },
            dispatcher = Dispatchers.IO,
        )

        try {
            coordinator.prepareCall(
                phoneNumber = "13800138000",
                contactName = "张三",
                objective = "确认发货",
                extraContext = null,
                openingLine = null,
                threadId = null,
            )
            waitUntil { coordinator.state.value.pendingProposal != null }
            assertEquals("prop_99", coordinator.state.value.pendingProposal?.proposalId)

            coordinator.confirmAndStartCall()
            waitUntil { coordinator.state.value.activeCallId == "call_99" }
            assertEquals("wss://lk.local", observer.connectedUrl)
            assertEquals("jwt_obs", observer.connectedToken)
            assertTrue(coordinator.state.value.isCallOverlayVisible)
            assertEquals("dialing", coordinator.state.value.callPhase)

            // Whisper while AI is handling call
            coordinator.sendWhisperHint("问他单号是多少", speakNow = true)
            waitUntil { whisperHttpCalls == 1 && !coordinator.state.value.isSendingWhisper }
            assertEquals(1, whisperHttpCalls)
            assertTrue("HTTP whisper succeeded so DataChannel fallback must not double-send", observer.whispers.isEmpty())

            // Toggle monitor audio mute/unmute
            coordinator.toggleMonitorAudio()
            assertFalse(coordinator.state.value.monitorAudioEnabled)
            assertEquals(false, observer.lastMonitorAudio)

            // Human takeover must keep SCO active (release_sco = false) and re-enable monitor audio
            coordinator.toggleHumanTakeover()
            waitUntil { coordinator.state.value.humanTakeover }
            assertEquals("human_takeover", coordinator.state.value.callPhase)
            assertTrue(coordinator.state.value.monitorAudioEnabled)
            assertEquals(listOf(true to false), observer.takeovers)

            // Remote transcript event updates captions
            assertNotNull(observer.eventSink)
            observer.eventSink!!.invoke(PstnObserverEvent.RemoteTranscript("单号是 SF123456"))
            waitUntil { coordinator.state.value.captions.any { it.text.contains("SF123456") } }
            assertTrue(coordinator.state.value.captions.any { it.text.contains("SF123456") })

            // Hang up call -> hits HTTP hangup, sends observer hangup, closes room, transitions to ended, and archives thread
            coordinator.hangUpCall()
            waitUntil { coordinator.state.value.callPhase == "ended" && archivedThreads.isNotEmpty() }
            assertEquals(1, hangupHttpCalls)
            assertEquals(listOf("user_hangup"), observer.hangups)
            assertTrue(observer.closedCount >= 1)
            assertFalse(coordinator.state.value.humanTakeover)
            assertEquals(listOf("th_pstn_99"), archivedThreads)

            // Dismiss ended overlay -> clears activeCallId and hides overlay
            coordinator.dismissEndedOverlay()
            assertEquals(null, coordinator.state.value.activeCallId)
            assertFalse(coordinator.state.value.isCallOverlayVisible)
        } finally {
            coordinator.release()
            server.shutdown()
        }
    }
}
