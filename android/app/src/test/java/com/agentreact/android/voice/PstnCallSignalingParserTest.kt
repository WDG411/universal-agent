package com.agentreact.android.voice

import com.agentreact.android.core.contacts.DeviceContactItem
import com.agentreact.android.core.contacts.DeviceContactsRepository
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Test

class PstnCallSignalingParserTest {
    @Test
    fun decodesCallStateAndDtmfSentEvents() {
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
    fun parsesNaturalLanguageOutboundIntentWithContacts() {
        val contacts = listOf(
            DeviceContactItem(id = "1", displayName = "张师傅", phoneNumber = "13800138000"),
            DeviceContactItem(id = "2", displayName = "李经理", phoneNumber = "13900139000"),
        )
        val parsed = DeviceContactsRepository.parseOutboundCallIntent(
            "帮我打给张师傅，告诉他快递放门口鞋柜上",
            contacts,
        )
        assertNotNull(parsed)
        assertEquals("张师傅", parsed?.contactName)
        assertEquals("13800138000", parsed?.phoneNumber)
        assertEquals("快递放门口鞋柜上", parsed?.objective)

        val directNum = DeviceContactsRepository.parseOutboundCallIntent("打给 138-0013-8000 确认下午两点见面")
        assertNotNull(directNum)
        assertEquals("13800138000", directNum?.phoneNumber)
        assertEquals("确认下午两点见面", directNum?.objective)

        assertNull(DeviceContactsRepository.parseOutboundCallIntent("今天天气怎么样？"))
    }
}
