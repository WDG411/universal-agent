package com.agentreact.android.ui.chat

import com.agentreact.android.core.network.ThreadMessageItem
import org.junit.Assert.assertEquals
import org.junit.Test

class PstnTranscriptClassifierTest {
    private fun msg(id: String, role: String, content: String) = ThreadMessageItem(
        id = id,
        role = role,
        content = content,
    )

    @Test
    fun flipsRolePerspectiveInsidePstnCallAndRestoresNormalChatAfterArchive() {
        val messages = listOf(
            msg("m0", "user", "帮我记一下快递单号"),
            msg("m1", "assistant", "好的，已记下"),
            msg(
                "m2",
                "user",
                "📞 【发起 AI 代打电话】\n- 联系人：张师傅（13800138000）\n- 沟通目标：快递放门口",
            ),
            msg("m3", "assistant", "喂张师傅你好，快递麻烦放门口就行。"),
            msg("m4", "user", "好嘞，我一会儿给你放门口鞋柜上。"),
            msg(
                "m5",
                "assistant",
                "📋 【代打电话归档】\n- 状态：通话已完成（AI 沟通完毕自动礼貌挂机）",
            ),
            msg("m6", "user", "他刚刚说放哪了？"),
            msg("m7", "assistant", "他说一会儿放门口鞋柜上。"),
        )

        val classified = PstnTranscriptClassifier.classify("📞 代打电话 · 张师傅", messages)
        assertEquals(
            listOf(
                ChatMessageRenderKind.NORMAL_USER,
                ChatMessageRenderKind.NORMAL_ASSISTANT,
                ChatMessageRenderKind.PSTN_KICKOFF_CARD,
                ChatMessageRenderKind.PSTN_SELF_CLONE,
                ChatMessageRenderKind.PSTN_REMOTE_SPEECH,
                ChatMessageRenderKind.PSTN_ARCHIVE_CARD,
                ChatMessageRenderKind.NORMAL_USER,
                ChatMessageRenderKind.NORMAL_ASSISTANT,
            ),
            classified.map { it.kind },
        )
        assertEquals("张师傅", classified[4].remoteLabel)
    }

    @Test
    fun treatsDedicatedPstnThreadWithoutKickoffAsCallTranscriptUntilArchive() {
        val messages = listOf(
            msg("m1", "assistant", "喂你好，我想问下今晚还有位置吗"),
            msg("m2", "user", "有的，请问几位？"),
        )
        val classified = PstnTranscriptClassifier.classify("📞 代打电话 · 潮汕牛肉火锅", messages)
        assertEquals(ChatMessageRenderKind.PSTN_SELF_CLONE, classified[0].kind)
        assertEquals(ChatMessageRenderKind.PSTN_REMOTE_SPEECH, classified[1].kind)
        assertEquals("潮汕牛肉火锅", classified[1].remoteLabel)
    }

    @Test
    fun leavesRegularConversationsUntouched() {
        val messages = listOf(
            msg("m1", "user", "今天天气怎么样"),
            msg("m2", "assistant", "今天晴转多云"),
        )
        val classified = PstnTranscriptClassifier.classify("天气查询", messages)
        assertEquals(ChatMessageRenderKind.NORMAL_USER, classified[0].kind)
        assertEquals(ChatMessageRenderKind.NORMAL_ASSISTANT, classified[1].kind)
    }
}
