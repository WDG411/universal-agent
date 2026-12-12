package com.agentreact.android.voice

import com.agentreact.android.core.network.AppPreferences
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.doubleOrNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class VoiceSignalingCodecTest {

    @Test
    fun `encodeSessionStart serializes custom voice, streamPcm, clientTts, kbIds and non-blank models`() {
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
            clientTts = true,
            streamPcm = true,
        )

        assertEquals("session_start", payload["type"]?.jsonPrimitive?.contentOrNull)
        assertEquals("thread-42", payload["thread_id"]?.jsonPrimitive?.contentOrNull)
        assertEquals("asr-sensevoice", payload["asr_model_id"]?.jsonPrimitive?.contentOrNull)
        assertEquals("voice-custom-1", payload["voice_id"]?.jsonPrimitive?.contentOrNull)
        assertEquals(JsonNull, payload["system_model_id"])
        assertEquals(1.15, payload["speed"]?.jsonPrimitive?.doubleOrNull ?: 0.0, 0.01)
        assertEquals(true, payload["stream_pcm"]?.jsonPrimitive?.booleanOrNull)
        assertEquals(true, payload["client_tts"]?.jsonPrimitive?.booleanOrNull)
        assertEquals(
            setOf("kb-1", "kb-2"),
            payload["kb_ids"]?.jsonArray?.mapNotNull { it.jsonPrimitive.contentOrNull }?.toSet(),
        )
        val modelsObj = payload["models"]!!.jsonObject
        assertEquals("gpt-4o", modelsObj["chat"]?.jsonPrimitive?.contentOrNull)
        assertFalse(modelsObj.containsKey("empty"))
    }

    @Test
    fun `encodeSessionStart for system voice omits stream_pcm when disabled`() {
        val prefs = AppPreferences(
            selectedVoiceId = "sys-zh-xiaoxiao",
            selectedVoiceIsSystem = true,
        )

        val payload = VoiceSignalingCodec.encodeSessionStart(
            threadId = "thread-9",
            prefs = prefs,
            clientTts = false,
            streamPcm = false,
        )

        assertEquals("sys-zh-xiaoxiao", payload["system_model_id"]?.jsonPrimitive?.contentOrNull)
        assertEquals(JsonNull, payload["voice_id"])
        assertFalse(payload.containsKey("stream_pcm"))
        assertEquals(false, payload["client_tts"]?.jsonPrimitive?.booleanOrNull)
    }

    @Test
    fun `decodeDownstream parses all supported signaling messages and ignores malformed json`() {
        assertEquals(
            VoiceSignalingMessage.VadState(speaking = true, turnId = null),
            VoiceSignalingCodec.decodeDownstream("""{"type":"vad_state","speaking":true}"""),
        )
        assertEquals(
            VoiceSignalingMessage.TurnStart(turnId = "t-1"),
            VoiceSignalingCodec.decodeDownstream("""{"type":"turn_start","turn_id":"t-1"}"""),
        )
        assertEquals(
            VoiceSignalingMessage.TurnStart(turnId = "t-2"),
            VoiceSignalingCodec.decodeDownstream("""{"type":"session_ready","turn_id":"t-2"}"""),
        )
        assertEquals(
            VoiceSignalingMessage.Transcript(turnId = "t-2", text = "你好"),
            VoiceSignalingCodec.decodeDownstream("""{"type":"transcript","turn_id":"t-2","text":"你好"}"""),
        )
        assertEquals(
            VoiceSignalingMessage.Token(turnId = "t-2", content = "世界"),
            VoiceSignalingCodec.decodeDownstream("""{"type":"token","turn_id":"t-2","content":"世界"}"""),
        )
        assertEquals(
            VoiceSignalingMessage.AudioMeta(turnId = "t-2", seq = 3, mediaType = "audio/pcm;rate=24000"),
            VoiceSignalingCodec.decodeDownstream("""{"type":"audio_meta","turn_id":"t-2","seq":3,"media_type":"audio/pcm;rate=24000"}"""),
        )
        assertEquals(
            VoiceSignalingMessage.AudioAbort(turnId = "t-2"),
            VoiceSignalingCodec.decodeDownstream("""{"type":"audio_abort","turn_id":"t-2"}"""),
        )
        assertEquals(
            VoiceSignalingMessage.Error(turnId = "t-2", message = "服务端繁忙"),
            VoiceSignalingCodec.decodeDownstream("""{"type":"error","turn_id":"t-2","message":"服务端繁忙"}"""),
        )
        assertEquals(
            VoiceSignalingMessage.Done(turnId = "t-2"),
            VoiceSignalingCodec.decodeDownstream("""{"type":"done","turn_id":"t-2"}"""),
        )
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

    @Test
    fun `decodeDownstream supports ready and parses error code including SESSION_REVOKED`() {
        assertEquals(
            VoiceSignalingMessage.TurnStart(turnId = null),
            VoiceSignalingCodec.decodeDownstream("""{"type":"ready"}"""),
        )
        assertEquals(
            VoiceSignalingMessage.TurnStart(turnId = "t-9"),
            VoiceSignalingCodec.decodeDownstream("""{"type":"ready","turn_id":"t-9"}"""),
        )
        assertEquals(
            VoiceSignalingMessage.Error(
                turnId = null,
                message = "登录会话已失效，请重新登录",
                code = "SESSION_REVOKED",
            ),
            VoiceSignalingCodec.decodeDownstream(
                """{"type":"error","code":"SESSION_REVOKED","message":"登录会话已失效，请重新登录"}""",
            ),
        )
    }
}
