package com.agentreact.android.ui.voice

import com.agentreact.android.core.network.PstnContact
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class PstnAssetsCardsTest {
    @Test
    fun nullContactReturnsDefaultSetupHintAndEmptyParts() {
        assertTrue(buildContactProfileSummaryParts(null).isEmpty())
        assertEquals(
            "未建立对方信息档案 · 点击补充称呼、背景、常去地点与沟通风格",
            formatContactProfileSummary(null),
        )
    }

    @Test
    fun blankFieldsFallbackToCallCountSummary() {
        val contact = PstnContact(
            id = "c1",
            displayName = "张师傅",
            phoneNumber = "13800138000",
            nickname = "   ",
            relationship = "",
            profileBackground = "\t",
            communicationTips = "",
            notes = " ",
            callCount = 3,
        )
        assertTrue(buildContactProfileSummaryParts(contact).isEmpty())
        assertEquals("已呼叫 3 次 · 点击补充对方信息档案", formatContactProfileSummary(contact))
    }

    @Test
    fun populatedFieldsPreserveExactDisplayOrderAndPrefix() {
        val contact = PstnContact(
            id = "c2",
            displayName = "王经理",
            phoneNumber = "13900139000",
            nickname = "王哥",
            relationship = "快递驿站老板",
            profileBackground = "小区东门",
            communicationTips = "说话直接",
            notes = "晚上八点关门",
            callCount = 5,
        )
        assertEquals(
            listOf("称呼：王哥", "快递驿站老板", "小区东门", "说话直接", "晚上八点关门"),
            buildContactProfileSummaryParts(contact),
        )
        assertEquals(
            "称呼：王哥 · 快递驿站老板 · 小区东门 · 说话直接 · 晚上八点关门",
            formatContactProfileSummary(contact),
        )
    }

    @Test
    fun partialFieldsIncludeOnlyNonBlankEntries() {
        val contact = PstnContact(
            id = "c3",
            nickname = "李阿姨",
            notes = "放门口鞋柜",
        )
        assertEquals(listOf("称呼：李阿姨", "放门口鞋柜"), buildContactProfileSummaryParts(contact))
        assertEquals("称呼：李阿姨 · 放门口鞋柜", formatContactProfileSummary(contact))
    }
}
