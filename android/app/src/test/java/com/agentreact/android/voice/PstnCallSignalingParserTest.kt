package com.agentreact.android.voice

import com.agentreact.android.core.contacts.DeviceContactsRepository
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Test

class PstnCallSignalingParserTest {
    @Test
    fun decodesCallStateDtmfAndWhisperAckEvents() {
        val rawCallState = """
            {"seq":10001,"timestamp_ms":1765860000123,"call_state":{"call_id":"call_1","state":"active","phone_number":"13800138000","contact_name":"张师傅","driver":"bluez_hfp","reason":"","duration_ms":1200}}
        """.trimIndent()
        val ev = PstnCallSignalingParser.decodeDownstream(rawCallState)
        assertEquals(
            PstnObserverEvent.CallStateChanged(
                callId = "call_1",
                state = "active",
                phoneNumber = "13800138000",
                contactName = "张师傅",
                driver = "bluez_hfp",
                reason = "",
                durationMs = 1200L,
            ),
            ev,
        )

        val rawDtmf = """{"seq":10002,"timestamp_ms":1765860000456,"dtmf_sent":{"call_id":"call_1","digit":"0"}}"""
        assertEquals(
            PstnObserverEvent.DtmfSent(callId = "call_1", digit = "0"),
            PstnCallSignalingParser.decodeDownstream(rawDtmf),
        )

        val rawWhisperAck = """{"seq":10003,"timestamp_ms":1765860000789,"whisper_ack":{"text":"同意改七点，要靠窗","speak_now":true}}"""
        assertEquals(
            PstnObserverEvent.WhisperAck(text = "同意改七点，要靠窗", speakNow = true),
            PstnCallSignalingParser.decodeDownstream(rawWhisperAck),
        )

        val encoded = PstnCallSignalingParser.encodeWhisper("同意改七点", speakNow = true)
        assertEquals("whisper_hint", encoded["type"]?.jsonPrimitive?.contentOrNull)
        assertEquals("同意改七点", encoded["text"]?.jsonPrimitive?.contentOrNull)
        assertEquals(true, encoded["speak_now"]?.jsonPrimitive?.booleanOrNull)

        val takeoverDefault = PstnCallSignalingParser.encodeTakeover(active = true)
        assertEquals("human_takeover", takeoverDefault["type"]?.jsonPrimitive?.contentOrNull)
        assertEquals(true, takeoverDefault["active"]?.jsonPrimitive?.booleanOrNull)
        assertEquals(false, takeoverDefault["release_sco"]?.jsonPrimitive?.booleanOrNull)

        val takeoverReleaseSco = PstnCallSignalingParser.encodeTakeover(active = true, releaseSco = true)
        assertEquals(true, takeoverReleaseSco["active"]?.jsonPrimitive?.booleanOrNull)
        assertEquals(true, takeoverReleaseSco["release_sco"]?.jsonPrimitive?.booleanOrNull)
    }

    @Test
    fun decodesTranscriptAndAssistantTokens() {
        val rawTranscript = """{"seq":2,"timestamp_ms":100,"transcript_final":{"turn_id":"asr-1","text":"喂，请问哪位？"}}"""
        assertEquals(
            PstnObserverEvent.RemoteTranscript("喂，请问哪位？"),
            PstnCallSignalingParser.decodeDownstream(rawTranscript),
        )

        val rawToken = """{"seq":3,"timestamp_ms":110,"assistant_token":{"turn_id":"t-1","text":"您好，麻烦放门口鞋柜。"}}"""
        assertEquals(
            PstnObserverEvent.AssistantToken("您好，麻烦放门口鞋柜。"),
            PstnCallSignalingParser.decodeDownstream(rawToken),
        )
    }

    @Test
    fun normalizesPhoneNumbersForDialing() {
        assertEquals("13800138000", DeviceContactsRepository.normalizePhoneForDial(" 138-0013 8000 "))
        assertEquals("+8613800138000", DeviceContactsRepository.normalizePhoneForDial("+86 138-0013-8000"))
    }
}
