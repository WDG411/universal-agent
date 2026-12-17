package com.agentreact.android

import com.agentreact.android.core.network.AuthorizedHttpTransport
import com.agentreact.android.core.network.ChatSseEvent
import com.agentreact.android.core.network.ChatThreadItem
import com.agentreact.android.core.network.KnowledgeBaseItem
import com.agentreact.android.core.network.KnowledgeDocumentItem
import com.agentreact.android.core.network.PstnTakeoverRequest
import com.agentreact.android.core.network.SseFrame
import com.agentreact.android.core.network.SseStreamClient
import com.agentreact.android.core.network.UserInfo
import com.agentreact.android.core.network.VoiceConfiguration
import com.agentreact.android.core.network.VoiceTranscribeResponse
import com.agentreact.android.core.network.VoiceWebRtcSessionResponse
import com.agentreact.android.core.update.BackendAndroidRelease
import com.agentreact.android.data.repository.ChatRepository
import com.agentreact.android.ui.navigation.SessionUiState
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * 验证 Android 客户端与全栈 Rust 网关（PR !265）核心协议契约一致性：
 * - 认证角色/管理员权限、会话 DTO、增量 SSE 帧（run_started/reasoning/delta/approval_required/done）、
 *   知识库 DTO、真实语音配置与 LiveKit HS256 会话字段、以及 Android OTA 发布结构。
 */
class RustBackendContractTest {

    private val json = Json {
        ignoreUnknownKeys = true
        coerceInputValues = true
        encodeDefaults = true
    }

    private fun newChatRepo(): ChatRepository {
        val transport = AuthorizedHttpTransport(
            baseUrlProvider = { "https://agent.wdg.ccwu.cc" },
            tokenProvider = { "test-token" },
            refreshTokenProvider = { "" },
            onTokensRefreshed = { _, _ -> },
            json = json,
        )
        return ChatRepository(transport, SseStreamClient(transport))
    }

    @Test
    fun userInfoAdminRoleUnlocksConsoleAccess() {
        val raw = """{"id":1,"username":"fuck","display_name":"fuck","email":"a@b.com","role":"admin","is_active":true}"""
        val user = json.decodeFromString<UserInfo>(raw)
        assertTrue(user.isAdmin)
        assertTrue(SessionUiState(currentUser = user).canAccessConsole)

        val memberRaw = """{"id":2,"username":"alice","role":"member"}"""
        val member = json.decodeFromString<UserInfo>(memberRaw)
        assertFalse(member.isAdmin)
        assertFalse(SessionUiState(currentUser = member).canAccessConsole)
    }

    @Test
    fun conversationDtoDecodesBothIdAndPinnedAliases() {
        val rustJson = """{"id":"conv_001","title":"Rust 架构","pinned":true,"updated_at":"2026-12-13T16:00:00Z"}"""
        val item = json.decodeFromString<ChatThreadItem>(rustJson)
        assertEquals("conv_001", item.threadId)
        assertEquals("Rust 架构", item.title)
        assertTrue(item.isPinned)
    }

    @Test
    fun chatSseDecodesRustIncrementalFrames() {
        val repo = newChatRepo()

        val started = repo.decodeChatSseFrame(
            SseFrame(
                id = "1-0",
                event = "run_started",
                data = """{"type":"run_started","run_id":"run_1","message_id":"msg_1"}""",
            ),
        )
        assertTrue(started is ChatSseEvent.RunStart)
        assertEquals("run_1", (started as ChatSseEvent.RunStart).runId)

        val reasoning = repo.decodeChatSseFrame(
            SseFrame(
                id = "2-0",
                event = "reasoning",
                data = """{"type":"reasoning","message_id":"msg_1","text":"思考中"}""",
            ),
        )
        assertTrue(reasoning is ChatSseEvent.Token)
        assertEquals("", (reasoning as ChatSseEvent.Token).content)
        assertEquals("思考中", reasoning.reasoning)

        val delta = repo.decodeChatSseFrame(
            SseFrame(
                id = "3-0",
                event = "delta",
                data = """{"type":"delta","message_id":"msg_1","text":"你好世界"}""",
            ),
        )
        assertTrue(delta is ChatSseEvent.Token)
        assertEquals("你好世界", (delta as ChatSseEvent.Token).content)

        val approval = repo.decodeChatSseFrame(
            SseFrame(
                id = "4-0",
                event = "approval_required",
                data = """{"approval_id":"apr_9","tool_name":"shell_exec","description":"需要确认"}""",
            ),
        )
        assertTrue(approval is ChatSseEvent.Interrupt)
        assertEquals("apr_9", (approval as ChatSseEvent.Interrupt).interrupt.interruptId)
        assertEquals("shell_exec", approval.interrupt.title)

        val done = repo.decodeChatSseFrame(
            SseFrame(
                id = "5-0",
                event = "done",
                data = """{"type":"done","finish_reason":"stop"}""",
            ),
        )
        assertTrue(done is ChatSseEvent.Done)
        assertEquals("stop", (done as ChatSseEvent.Done).status)
    }

    @Test
    fun voiceConfigAndLiveKitSessionDecodeRustPayloads() {
        val cfgRaw = """{"default_voice":null,"voices":[{"id":"vp_1","name":"我的声音","status":"ready","language":"zh-CN","sample_rate":24000}]}"""
        val cfg = json.decodeFromString<VoiceConfiguration>(cfgRaw)
        assertEquals(1, cfg.voices.size)
        assertEquals("vp_1", cfg.voices[0].id)
        assertEquals("ready", cfg.voices[0].status)

        val sessionRaw = """{"session_id":"vs_1_123","livekit_url":"wss://agent.wdg.ccwu.cc/rtc","token":"eyJ.abc.def","room_name":"room_conv_1","voice_id":"vp_1","output_sample_rate":24000}"""
        val session = json.decodeFromString<VoiceWebRtcSessionResponse>(sessionRaw)
        assertEquals("wss://agent.wdg.ccwu.cc/rtc", session.url)
        assertEquals("room_conv_1", session.room)
        assertEquals("eyJ.abc.def", session.token)
        assertEquals("vs_1_123", session.sessionId)
    }

    @Test
    fun knowledgeDtosDecodeRustPayload() {
        val kbRaw = """{"id":"kb_1","name":"技术文档","description":"说明","embedding_model":"text-embedding-v3","doc_count":3,"updated_at":"2026-12-13T16:00:00Z"}"""
        val kb = json.decodeFromString<KnowledgeBaseItem>(kbRaw)
        assertEquals("kb_1", kb.kbId)
        assertEquals(3, kb.readyDocCount)

        val docRaw = """{"id":"doc_1","kb_id":"kb_1","title":"readme.md","file_name":"readme.md","mime_type":"text/markdown","size_bytes":1024,"chunk_count":12,"status":"ready","created_at":"2026-12-13T16:00:00Z"}"""
        val doc = json.decodeFromString<KnowledgeDocumentItem>(docRaw)
        assertEquals("doc_1", doc.docId)
        assertEquals("readme.md", doc.name)
        assertEquals(12, doc.childChunks)
    }

    @Test
    fun androidReleaseDtoDecodesRustUpdatePayload() {
        val lenientJson = Json {
            ignoreUnknownKeys = true
            isLenient = true
            coerceInputValues = true
        }
        val relRaw = """{"update_available":true,"force_update":false,"version":"0.1.42","version_code":42,"download_url":"https://github.com/WDG411/universal-agent/releases/download/android-dev/universal-agent-android-dev.apk","sha256":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","release_notes":"Rust 对齐","mandatory":false,"published_at":"2026-12-17T16:36:21Z"}"""
        val rel = lenientJson.decodeFromString<BackendAndroidRelease>(relRaw)
        assertEquals(42, rel.buildNumber)
        assertEquals("0.1.42", rel.versionName)
        assertTrue(rel.apkUrl.startsWith("https://github.com/WDG411/universal-agent/releases/download/"))
        assertEquals(64, rel.sha256.length)
        assertNotNull(rel.notes)

        // 兼容历史后端返回数字 published_at 与 null sha256
        val legacyRaw = """{"version":"0.1.132","version_code":132,"download_url":"https://github.com/WDG411/universal-agent/releases/download/android-dev/universal-agent-android-dev.apk","sha256":null,"published_at":1765641600}"""
        val legacy = lenientJson.decodeFromString<BackendAndroidRelease>(legacyRaw)
        assertEquals(132, legacy.buildNumber)
        assertEquals("", legacy.sha256)
        assertEquals("1765641600", legacy.publishedAt)
    }

    @Test
    fun pstnRemoteTakeoverAndVoiceTranscribeContractsMatchRustGateway() {
        val reqJson = json.encodeToString(
            PstnTakeoverRequest(callId = "call_99", active = true, releaseSco = false),
        )
        assertTrue(reqJson.contains("\"call_id\":\"call_99\""))
        assertTrue(reqJson.contains("\"active\":true"))
        assertTrue(reqJson.contains("\"release_sco\":false"))

        val asrRaw = """{"text":"帮我改成晚上八点","lang":"zh","emotion":"neutral","duration_ms":1840,"asr_ms":112}"""
        val asr = json.decodeFromString<VoiceTranscribeResponse>(asrRaw)
        assertEquals("帮我改成晚上八点", asr.text)
        assertEquals("zh", asr.lang)
        assertEquals(1840L, asr.durationMs)
    }
}
