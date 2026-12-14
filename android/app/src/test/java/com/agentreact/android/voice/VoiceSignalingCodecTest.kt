package com.agentreact.android.voice

import com.agentreact.android.core.network.AppPreferences
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.doubleOrNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.longOrNull
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class VoiceSignalingCodecTest {

    @Test
    fun `encodeSessionStart serializes custom voice, kbIds and non-blank models without legacy ws fields`() {
        val prefs = AppPreferences(
            selectedAsrId = "asr-sensevoice",
            selectedVoiceId = "voice-custom-1",
            selectedVoiceIsSystem = false,
            speechSpeed = 1.15f,
            mountedKbIds = setOf("kb-1", "kb-2"),
            selectedModels = mapOf("chat" to "gpt-4o", "empty" to "   "),
        )

        val payload = VoiceSignalingCodec.encodeSessionStart(
            threadId = "thread-42",
            prefs = prefs,
        )

        assertEquals("session_start", payload["type"]?.jsonPrimitive?.contentOrNull)
        assertEquals("thread-42", payload["thread_id"]?.jsonPrimitive?.contentOrNull)
        assertEquals("asr-sensevoice", payload["asr_model_id"]?.jsonPrimitive?.contentOrNull)
        assertEquals("voice-custom-1", payload["voice_id"]?.jsonPrimitive?.contentOrNull)
        assertEquals(JsonNull, payload["system_model_id"])
        assertEquals(1.15, payload["speed"]?.jsonPrimitive?.doubleOrNull ?: 0.0, 0.01)
        assertFalse(payload.containsKey("asr_mode"))
        assertFalse(payload.containsKey("stream_pcm"))
        assertFalse(payload.containsKey("client_tts"))
        assertEquals(
            setOf("kb-1", "kb-2"),
            payload["kb_ids"]?.jsonArray?.mapNotNull { it.jsonPrimitive.contentOrNull }?.toSet(),
        )
        val modelsObj = payload["models"]!!.jsonObject
        assertEquals("gpt-4o", modelsObj["chat"]?.jsonPrimitive?.contentOrNull)
        assertFalse(modelsObj.containsKey("empty"))
    }

    @Test
    fun `encodeSessionStart serializes system voice with null voice_id`() {
        val prefs = AppPreferences(
            selectedVoiceId = "sys-zh-xiaoxiao",
            selectedVoiceIsSystem = true,
        )

        val payload = VoiceSignalingCodec.encodeSessionStart(
            threadId = "thread-9",
            prefs = prefs,
        )

        assertEquals("sys-zh-xiaoxiao", payload["system_model_id"]?.jsonPrimitive?.contentOrNull)
        assertEquals(JsonNull, payload["voice_id"])
        assertFalse(payload.containsKey("asr_mode"))
        assertFalse(payload.containsKey("stream_pcm"))
        assertFalse(payload.containsKey("client_tts"))
    }

    @Test
    fun `roundtrip encodes and decodes all 11 standard DataChannel signaling events`() {
        val events = listOf(
            VoiceSignalingMessage.SessionReady(
                sessionId = "sess-01",
                outputSampleRate = 24_000,
                seq = 1L,
                timestampMs = 1_700_000_000_001L,
            ),
            VoiceSignalingMessage.VadState(
                speaking = true,
                amplitude = 0.42f,
                turnCompleteProb = 0.15f,
                seq = 2L,
                timestampMs = 1_700_000_000_020L,
            ),
            VoiceSignalingMessage.TurnStart(
                turnId = "t-1",
                seq = 3L,
                timestampMs = 1_700_000_000_080L,
            ),
            VoiceSignalingMessage.TranscriptPartial(
                turnId = "t-1",
                text = "今天天气",
                seq = 4L,
                timestampMs = 1_700_000_000_120L,
            ),
            VoiceSignalingMessage.TranscriptFinal(
                turnId = "t-1",
                text = "今天天气怎么样？",
                seq = 5L,
                timestampMs = 1_700_000_000_300L,
            ),
            VoiceSignalingMessage.SoftPause(
                turnId = "t-1",
                fadeOutMs = 30,
                seq = 6L,
                timestampMs = 1_700_000_000_500L,
            ),
            VoiceSignalingMessage.ResumePlayback(
                turnId = "t-1",
                seq = 7L,
                timestampMs = 1_700_000_000_560L,
            ),
            VoiceSignalingMessage.HardCancel(
                turnId = "t-1",
                reason = "sustained_user_speech",
                seq = 8L,
                timestampMs = 1_700_000_000_700L,
            ),
            VoiceSignalingMessage.AssistantToken(
                turnId = "t-2",
                text = "今天晴朗微风。",
                seq = 9L,
                timestampMs = 1_700_000_000_800L,
            ),
            VoiceSignalingMessage.TurnDone(
                turnId = "t-2",
                ttfaMs = 340,
                e2eMs = 1_180,
                seq = 10L,
                timestampMs = 1_700_000_000_950L,
            ),
            VoiceSignalingMessage.Error(
                turnId = null,
                message = "登录会话已失效，请重新登录",
                code = "SESSION_REVOKED",
                seq = 11L,
                timestampMs = 1_700_000_001_000L,
            ),
        )

        for (event in events) {
            val encoded = VoiceSignalingCodec.encodeDownstream(event).toString()
            val decoded = VoiceSignalingCodec.decodeDownstream(encoded)
            assertEquals("Roundtrip failed for $encoded", event, decoded)
        }
    }

    @Test
    fun `turn_start encodes as Proto3 oneof JSON and unlocks VoiceTurnGate after interrupt`() {
        val event = VoiceSignalingMessage.TurnStart(
            turnId = "t-2",
            seq = 12L,
            timestampMs = 1_700_000_001_200L,
        )
        val encoded = VoiceSignalingCodec.encodeDownstream(event)
        assertFalse(encoded.containsKey("type"))
        assertEquals(12L, encoded["seq"]?.jsonPrimitive?.longOrNull)
        assertEquals(1_700_000_001_200L, encoded["timestamp_ms"]?.jsonPrimitive?.longOrNull)
        assertEquals("t-2", encoded["turn_start"]?.jsonObject?.get("turn_id")?.jsonPrimitive?.contentOrNull)

        val gate = VoiceTurnGate()
        assertTrue(gate.onTurnStart("t-1"))
        gate.interrupt()
        assertFalse(gate.acceptIncoming("t-1"))
        assertTrue(gate.shouldDrop("t-1"))

        val decoded = VoiceSignalingCodec.decodeDownstream(
            """{"seq":12,"timestamp_ms":1700000001200,"turn_start":{"turn_id":"t-2"}}""",
        )
        assertEquals(event, decoded)
        val turnStart = decoded as VoiceSignalingMessage.TurnStart
        assertTrue(gate.onTurnStart(turnStart.turnId))
        assertEquals("t-2", gate.currentTurnId())
        assertTrue(gate.acceptIncoming("t-2"))
        assertFalse(gate.shouldDrop("t-2"))
    }

    @Test
    fun `decodeDownstream supports typed payload envelope and flat json formats`() {
        assertEquals(
            VoiceSignalingMessage.SoftPause(
                turnId = "turn-9",
                fadeOutMs = 30,
                seq = 5L,
                timestampMs = 1120L,
            ),
            VoiceSignalingCodec.decodeDownstream(
                """{"seq":5,"timestamp_ms":1120,"type":"soft_pause","payload":{"turn_id":"turn-9","fade_out_ms":30}}""",
            ),
        )
        assertEquals(
            VoiceSignalingMessage.TurnDone(
                turnId = "turn-9",
                ttfaMs = 280,
                e2eMs = 960,
                seq = 8L,
                timestampMs = 2100L,
            ),
            VoiceSignalingCodec.decodeDownstream(
                """{"seq":8,"timestamp_ms":2100,"type":"turn_done","payload":{"turn_id":"turn-9","ttfa_ms":280,"e2e_ms":960}}""",
            ),
        )
        assertEquals(
            VoiceSignalingMessage.VadState(speaking = true, turnId = null),
            VoiceSignalingCodec.decodeDownstream("""{"type":"vad_state","speaking":true}"""),
        )
        assertEquals(
            VoiceSignalingMessage.SessionReady(sessionId = "s-1", outputSampleRate = 24_000, turnId = "t-2"),
            VoiceSignalingCodec.decodeDownstream("""{"type":"session_ready","session_id":"s-1","output_sample_rate":24000,"turn_id":"t-2"}"""),
        )
        assertEquals(
            VoiceSignalingMessage.TranscriptFinal(turnId = "t-2", text = "你好"),
            VoiceSignalingCodec.decodeDownstream("""{"type":"transcript","turn_id":"t-2","text":"你好"}"""),
        )
        assertEquals(
            VoiceSignalingMessage.AssistantToken(turnId = "t-2", text = "世界"),
            VoiceSignalingCodec.decodeDownstream("""{"type":"token","turn_id":"t-2","content":"世界"}"""),
        )
        assertEquals(
            VoiceSignalingMessage.TurnDone(turnId = "t-2"),
            VoiceSignalingCodec.decodeDownstream("""{"type":"done","turn_id":"t-2"}"""),
        )
        assertNull(VoiceSignalingCodec.decodeDownstream("""{"type":"audio_meta","turn_id":"t-2","seq":1}"""))
        assertNull(VoiceSignalingCodec.decodeDownstream("""{"type":"audio_abort","turn_id":"t-2"}"""))
        assertNull(VoiceSignalingCodec.decodeDownstream("not-json"))
        assertNull(VoiceSignalingCodec.decodeDownstream("""{"type":"unknown_event"}"""))
    }

    @Test
    fun `VoiceTurnGate drops stale turns after interrupt and clears activeTurnId only on matching done`() {
        val gate = VoiceTurnGate()

        assertTrue(gate.onTurnStart("turn-1"))
        assertEquals("turn-1", gate.currentTurnId())
        assertTrue(gate.acceptIncoming("turn-1"))
        assertFalse(gate.acceptIncoming("turn-0"))
        assertTrue(gate.shouldDrop("turn-0"))

        // 不匹配的 done 不应误清当前活跃 turn-1
        gate.onDone("turn-0")
        assertEquals("turn-1", gate.currentTurnId())

        // 打断后抑制所有旧帧，直到新 turn_start 到来
        gate.interrupt()
        assertNull(gate.currentTurnId())
        assertFalse(gate.acceptIncoming("turn-1"))
        assertTrue(gate.shouldDrop("turn-1"))
        assertTrue(gate.shouldDrop(null))

        assertTrue(gate.onTurnStart("turn-2"))
        assertTrue(gate.acceptIncoming("turn-2"))
        assertFalse(gate.shouldDrop("turn-2"))

        // 匹配的 done 清零活跃 turn
        gate.onDone("turn-2")
        assertNull(gate.currentTurnId())
    }
}
