package com.agentreact.android.ui.chat

import com.agentreact.android.core.network.AsyncComplianceViolationEvent
import com.agentreact.android.core.network.ChatSseEvent
import com.agentreact.android.core.network.ChatThreadItem
import com.agentreact.android.core.network.InterruptPayload
import com.agentreact.android.core.network.KnowledgeSourceItem
import com.agentreact.android.core.network.ThreadMessageItem
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ChatStreamReducerTest {

    private fun initialState(): ChatUiState = ChatUiState(
        threads = listOf(ChatThreadItem(threadId = "t-1", title = "新对话")),
        activeThreadId = "t-1",
        messages = listOf(
            ThreadMessageItem(id = "u-1", role = "user", content = "帮我查资料"),
            ThreadMessageItem(id = "a-1", role = "assistant", content = ""),
        ),
        isStreaming = true,
    )

    @Test
    fun `token events accumulate content and reasoning incrementally`() {
        var state = initialState()
        state = ChatStreamReducer.reduce(state, "a-1", ChatSseEvent.Token("a-1", "你好", "先分析"))
        state = ChatStreamReducer.reduce(state, "a-1", ChatSseEvent.Token("a-1", "，世界", "再回答"))

        val assistant = state.messages.first { it.id == "a-1" }
        assertEquals("你好，世界", assistant.content)
        assertEquals("先分析再回答", assistant.reasoning)
    }

    @Test
    fun `tool_call and tool_result attach output and sources in normal order`() {
        var state = initialState()
        val src = KnowledgeSourceItem(parentId = "p-1", fileName = "spec.md", content = "摘录")

        state = ChatStreamReducer.reduce(state, "a-1", ChatSseEvent.ToolCall("tc-1", "search_kb"))
        state = ChatStreamReducer.reduce(
            state,
            "a-1",
            ChatSseEvent.ToolResult(
                toolCallId = "tc-1",
                name = "search_kb",
                output = "命中 1 条",
                isError = false,
                sources = listOf(src),
            ),
        )

        val tc = state.messages.first { it.id == "a-1" }.toolCalls.single()
        assertEquals("tc-1", tc.toolCallId)
        assertEquals("search_kb", tc.name)
        assertEquals("命中 1 条", tc.output)
        assertEquals(1, tc.sources.size)
    }

    @Test
    fun `out-of-order tool_result before tool_call is preserved without duplication`() {
        var state = initialState()

        // tool_result 先于 tool_call 到达
        state = ChatStreamReducer.reduce(
            state,
            "a-1",
            ChatSseEvent.ToolResult(
                toolCallId = "tc-oo",
                name = "",
                output = "结果先到",
                isError = false,
            ),
        )
        // 随后 tool_call 到达补齐工具名
        state = ChatStreamReducer.reduce(state, "a-1", ChatSseEvent.ToolCall("tc-oo", "web_search"))

        val calls = state.messages.first { it.id == "a-1" }.toolCalls
        assertEquals(1, calls.size)
        assertEquals("tc-oo", calls[0].toolCallId)
        assertEquals("web_search", calls[0].name)
        assertEquals("结果先到", calls[0].output)
    }

    @Test
    fun `interrupt sets pendingInterrupt and done records duration`() {
        var state = initialState()
        val interrupt = InterruptPayload(
            interruptId = "int-99",
            kind = "approval",
            title = "确认发送邮件",
        )

        state = ChatStreamReducer.reduce(state, "a-1", ChatSseEvent.Interrupt(interrupt))
        assertEquals("int-99", state.pendingInterrupt?.interruptId)

        state = ChatStreamReducer.reduce(state, "a-1", ChatSseEvent.Done(status = "interrupted", durationMs = 1234L))
        assertEquals(1234L, state.messages.first { it.id == "a-1" }.durationMs)
    }

    @Test
    fun `async compliance violation replaces matching message or last assistant message`() {
        val state = initialState()

        // 命中 messageId
        val byId = ChatStreamReducer.applyAsyncComplianceViolation(
            state,
            AsyncComplianceViolationEvent(
                threadId = "t-1",
                messageId = "a-1",
                notice = "触发合规策略",
                violatedRules = listOf("RULE_A"),
            ),
        )
        val matchedMsg = byId.messages.first { it.id == "a-1" }
        assertNotNull(matchedMsg.complianceViolation)
        assertEquals("触发合规策略", matchedMsg.complianceViolation?.notice)
        assertEquals(listOf("RULE_A"), matchedMsg.complianceViolation?.violatedRules)

        // 未知 messageId 时兜底命中最后一条未违规助手消息
        val fallback = ChatStreamReducer.applyAsyncComplianceViolation(
            state,
            AsyncComplianceViolationEvent(
                threadId = "t-1",
                messageId = "server-msg-id",
                notice = "兜底替换",
                violatedRules = listOf("RULE_B"),
            ),
        )
        assertEquals("兜底替换", fallback.messages.first { it.id == "a-1" }.complianceViolation?.notice)

        // 不属于当前活跃会话时忽略
        val ignored = ChatStreamReducer.applyAsyncComplianceViolation(
            state,
            AsyncComplianceViolationEvent(
                threadId = "other-thread",
                messageId = "a-1",
                notice = "不应生效",
                violatedRules = listOf("RULE_C"),
            ),
        )
        assertNull(ignored.messages.first { it.id == "a-1" }.complianceViolation)
        assertTrue(ignored == state)
    }

    @Test
    fun `syncs server message_id on token for streaming message_remove and clears content on violation`() {
        var state = ChatUiState(
            threads = listOf(ChatThreadItem(threadId = "t-1", title = "新对话")),
            activeThreadId = "t-1",
            messages = listOf(
                ThreadMessageItem(id = "u-1", role = "user", content = "测试"),
                ThreadMessageItem(id = "local_assistant_1", role = "assistant", content = ""),
            ),
            isStreaming = true,
        )

        // 首个带服务端 messageId 的 Token 同步本地占位 ID
        state = ChatStreamReducer.reduce(
            state,
            "local_assistant_1",
            ChatSseEvent.Token(messageId = "srv-msg-1", content = "正在查询…", reasoning = "思考中"),
        )
        assertEquals("srv-msg-1", state.messages.last().id)
        assertEquals("正在查询…", state.messages.last().content)

        // 流式期 MessageRemove 精准撤回过渡消息
        state = ChatStreamReducer.reduce(
            state,
            "local_assistant_1",
            ChatSseEvent.MessageRemove(messageId = "srv-msg-1"),
        )
        assertEquals(1, state.messages.size)

        // 撤回后正式回复到达并关联新服务端 ID
        state = ChatStreamReducer.reduce(
            state,
            "local_assistant_1",
            ChatSseEvent.Token(messageId = "srv-msg-2", content = "最终回答", reasoning = "推理过程"),
        )
        assertEquals(2, state.messages.size)
        assertEquals("srv-msg-2", state.messages.last().id)

        // 异步合规事件精准命中 srv-msg-2 并清空原 content 与 reasoning
        val violated = ChatStreamReducer.applyAsyncComplianceViolation(
            state,
            AsyncComplianceViolationEvent(
                threadId = "t-1",
                messageId = "srv-msg-2",
                notice = "内容已拦截",
                violatedRules = listOf("RULE_SAFETY"),
            ),
        )
        val target = violated.messages.first { it.id == "srv-msg-2" }
        assertEquals("", target.content)
        assertNull(target.reasoning)
        assertEquals("内容已拦截", target.complianceViolation?.notice)
    }
}
