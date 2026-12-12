package com.agentreact.android.ui.chat

import com.agentreact.android.core.network.SseFrame
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ChatDiagnosticsLogTest {

    @Test
    fun `consecutive token frames merge into single batch and close on non-token or finishStream`() {
        var turns = emptyList<DiagnosticTurn>()

        val (t1, s1) = ChatDiagnosticsLog.appendFrame(
            turns = turns,
            frame = SseFrame(event = "run_start", data = """{"run_id":"run-1"}"""),
            prompt = "你好",
        )
        assertNull(s1)
        assertEquals(1, t1.size)
        assertEquals("run-1", t1.first().latestRunId)
        assertTrue(t1.first().rows.first().timestamp.matches(Regex("\\d{2}:\\d{2}:\\d{2}")))
        turns = t1

        val (t2, _) = ChatDiagnosticsLog.appendFrame(
            turns = turns,
            frame = SseFrame(event = "token", data = """{"message_id":"m-1","content":"你"}"""),
        )
        val (t3, _) = ChatDiagnosticsLog.appendFrame(
            turns = t2,
            frame = SseFrame(event = "token", data = """{"message_id":"m-1","content":"好！","reasoning":"思考中"}"""),
        )

        val rows = t3.first().rows
        assertEquals(2, rows.size)
        val tokenRow = rows.last()
        val batch = tokenRow.tokenBatch
        assertNotNull(batch)
        assertEquals(2, batch!!.count)
        assertEquals("m-1", batch.messageId)
        assertEquals("你好！", batch.content)
        assertEquals("思考中", batch.reasoning)
        assertFalse(batch.finished)

        val finished = ChatDiagnosticsLog.finishStream(t3)
        assertTrue(finished.first().rows.last().tokenBatch!!.finished)
    }

    @Test
    fun `state_update extracts formatted live state json and closes open token batch`() {
        val (t1, _) = ChatDiagnosticsLog.appendFrame(
            turns = emptyList(),
            frame = SseFrame(event = "token", data = """{"message_id":"m-1","content":"hi"}"""),
        )
        val (t2, liveState) = ChatDiagnosticsLog.appendFrame(
            turns = t1,
            frame = SseFrame(event = "state_update", data = """{"step":2,"node":"agent"}"""),
        )

        assertNotNull(liveState)
        assertTrue(liveState!!.contains("\"node\": \"agent\""))
        assertTrue(t2.first().rows.first().tokenBatch!!.finished)
        assertEquals("state_update", t2.first().rows.last().eventName)
    }

    @Test
    fun `retains at most MAX_TURNS_PER_THREAD recent turns to bound memory`() {
        var turns = emptyList<DiagnosticTurn>()
        for (i in 1..25) {
            val (next, _) = ChatDiagnosticsLog.appendFrame(
                turns = turns,
                frame = SseFrame(event = "run_start", data = """{"run_id":"run-$i"}"""),
                prompt = "第 $i 轮提问",
            )
            turns = next
        }

        assertEquals(ChatDiagnosticsLog.MAX_TURNS_PER_THREAD, turns.size)
        assertEquals("run-6", turns.first().latestRunId)
        assertEquals("run-25", turns.last().latestRunId)
    }

    @Test
    fun `isAllowedInspectorWebUrl allows only http and https schemes`() {
        assertTrue(isAllowedInspectorWebUrl("https://example.com/path"))
        assertTrue(isAllowedInspectorWebUrl("HTTP://example.com"))
        assertFalse(isAllowedInspectorWebUrl("file:///etc/hosts"))
        assertFalse(isAllowedInspectorWebUrl("content://com.example.provider/secret"))
        assertFalse(isAllowedInspectorWebUrl("intent://scan/#Intent;end"))
        assertFalse(isAllowedInspectorWebUrl("javascript:alert(1)"))
        assertFalse(isAllowedInspectorWebUrl(null))
        assertFalse(isAllowedInspectorWebUrl(""))
    }
}
