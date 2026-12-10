package com.agentreact.android.core.voice

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class OnDeviceSentenceChunkerTest {
    @Test
    fun `splits first clause quickly and cleans markdown`() {
        val chunker = OnDeviceSentenceChunker()
        val first = chunker.feed("你好世界，")
        assertEquals(listOf("你好世界，"), first)

        val second = chunker.feed("这是**加粗**测试代码：```kotlin\nval x = 1\n```继续说吧。")
        assertTrue(second.isNotEmpty())
        assertTrue(second.joinToString("").contains("代码见文字回复"))

        val tail = chunker.flush()
        assertTrue(tail.isEmpty() || tail.all { it.isNotBlank() })
    }
}
