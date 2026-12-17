package com.agentreact.android.voice

import com.agentreact.android.core.audio.formatPlaybackSpeed
import com.agentreact.android.core.audio.formatRecordingClock
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PstnCallStateReducerTest {
    private fun dialingState(): PstnReducerState = PstnReducerState(
        ui = PstnMonitorUiState(
            activeCallId = "call_1",
            activeThreadId = "thread_1",
            phoneNumber = "13800138000",
            callPhase = "dialing",
        ),
    )

    @Test
    fun transitionsFromDialingToActiveAndStartsTimerOnce() {
        val r1 = PstnCallStateReducer.reduce(
            current = dialingState(),
            event = PstnObserverEvent.CallStateChanged(callId = "call_1", state = "active"),
            timerRunning = false,
        )
        assertEquals("active", r1.state.ui.callPhase)
        assertEquals(PstnReducerEffect.START_CALL_TIMER, r1.effect)

        val r2 = PstnCallStateReducer.reduce(
            current = r1.state,
            event = PstnObserverEvent.CallStateChanged(callId = "call_1", state = "active"),
            timerRunning = true,
        )
        assertEquals(PstnReducerEffect.NONE, r2.effect)
    }

    @Test
    fun terminalStateHumanizesReasonClearsPendingBufferAndDropsLateFrames() {
        var st = PstnCallStateReducer.reduce(
            dialingState(),
            PstnObserverEvent.CallStateChanged(callId = "call_1", state = "active"),
        ).state
        st = PstnCallStateReducer.reduce(st, PstnObserverEvent.AssistantToken("正在说一半")).state
        assertEquals(1, st.ui.captions.size)
        assertTrue(st.pendingAssistantText.isNotEmpty())

        val ended = PstnCallStateReducer.reduce(
            st,
            PstnObserverEvent.CallStateChanged(
                callId = "call_1",
                state = "failed",
                reason = "carrier_no_answer",
            ),
        )
        assertEquals("failed", ended.state.ui.callPhase)
        assertEquals(PstnReducerEffect.FINISH_CALL_OVERLAY, ended.effect)
        assertEquals("运营商提示无人接听/关机/占线，已自动挂机", ended.state.ui.endReason)
        assertEquals("", ended.state.pendingAssistantText)

        // Late transcripts, tokens, DTMF, and state flips after hangup must be ignored.
        val afterToken = PstnCallStateReducer.reduce(ended.state, PstnObserverEvent.AssistantToken("残余回复"))
        val afterTranscript = PstnCallStateReducer.reduce(afterToken.state, PstnObserverEvent.RemoteTranscript("请稍后再拨"))
        val afterActive = PstnCallStateReducer.reduce(
            afterTranscript.state,
            PstnObserverEvent.CallStateChanged(callId = "call_1", state = "active"),
        )
        assertEquals("failed", afterActive.state.ui.callPhase)
        assertEquals(ended.state.ui.captions, afterActive.state.ui.captions)
        assertEquals(PstnReducerEffect.NONE, afterActive.effect)
    }

    @Test
    fun humanizesUnansweredTimeoutAndVoicemailReasons() {
        val ended = PstnCallStateReducer.reduce(
            dialingState(),
            PstnObserverEvent.CallStateChanged(
                callId = "call_1",
                state = "failed",
                reason = "no_answer_timeout",
            ),
        )
        assertEquals("响铃超时无人接听，已自动挂机", ended.state.ui.endReason)

        val vmEnded = PstnCallStateReducer.reduce(
            dialingState(),
            PstnObserverEvent.CallStateChanged(
                callId = "call_1",
                state = "ended",
                reason = "voicemail",
            ),
        )
        assertEquals("遇到语音信箱或对方 AI 秘书，已自动挂机", vmEnded.state.ui.endReason)
    }

    @Test
    fun appendsOwnerWhisperCaptionDistinctFromAiAndRemote() {
        val active = PstnCallStateReducer.reduce(
            dialingState(),
            PstnObserverEvent.CallStateChanged(callId = "call_1", state = "active"),
        ).state
        val afterWhisper = PstnCallStateReducer.reduce(
            active,
            PstnObserverEvent.WhisperAck(text = "同意改七点", speakNow = true),
        ).state
        assertEquals(1, afterWhisper.ui.captions.size)
        assertEquals(PstnCaptionSpeaker.OWNER_WHISPER, afterWhisper.ui.captions.first().speaker)
        assertEquals("同意改七点（立即转达）", afterWhisper.ui.captions.first().text)
    }

    @Test
    fun setupDraftReportsHasContentOnlyWhenAnyUserFieldIsNonBlank() {
        assertFalse(PstnSetupDraft().hasContent)
        assertFalse(PstnSetupDraft(phoneNumber = "   ", objective = "\t").hasContent)
        assertTrue(PstnSetupDraft(phoneNumber = "13800138000").hasContent)
        assertTrue(PstnSetupDraft(contactName = "张师傅").hasContent)
        assertTrue(PstnSetupDraft(objective = "放门口鞋柜").hasContent)
        assertTrue(PstnSetupDraft(extraContext = "别按门铃").hasContent)
        assertTrue(PstnSetupDraft(customOpeningLine = "你好").hasContent)
    }

    @Test
    fun formatsRecordingClockAndPlaybackSpeedCleanly() {
        assertEquals("00:00", formatRecordingClock(0L))
        assertEquals("00:00", formatRecordingClock(-500L))
        assertEquals("00:05", formatRecordingClock(5_200L))
        assertEquals("01:42", formatRecordingClock(102_900L))
        assertEquals("1.0x", formatPlaybackSpeed(1.0f))
        assertEquals("1.25x", formatPlaybackSpeed(1.25f))
        assertEquals("1.5x", formatPlaybackSpeed(1.5f))
        assertEquals("2.0x", formatPlaybackSpeed(2.0f))
    }
}
