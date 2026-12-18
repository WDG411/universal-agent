package com.agentreact.android.ui.settings

import com.agentreact.android.core.network.VoiceModelOption
import com.agentreact.android.core.network.VoiceProfile
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * A3 接缝：SettingsVoiceSubPage 系统/专属音色配对状态、试听启停互斥与自定义试听文案逻辑单测。
 */
class SettingsVoiceSubPageLogicTest {

    @Test
    fun `resolveActiveVoiceSelection pairs system voice over custom voice and matches preview state`() {
        val sys = VoiceModelOption(id = "sys_edge_xiaoxiao", label = "晓晓")
        val custom = VoiceProfile(id = "vp_1", name = "我的音色", status = "ready")

        val sysState = resolveActiveVoiceSelection(
            activeSystemVoice = sys,
            activeCustomVoice = custom,
            preview = VoicePreviewUiState(loadingVoiceId = "sys_edge_xiaoxiao"),
        )
        assertEquals("sys_edge_xiaoxiao", sysState.activeVoiceId)
        assertTrue(sysState.isSystem)
        assertTrue(sysState.isLoading)
        assertFalse(sysState.isPlaying)

        val customState = resolveActiveVoiceSelection(
            activeSystemVoice = null,
            activeCustomVoice = custom,
            preview = VoicePreviewUiState(playingVoiceId = "vp_1"),
        )
        assertEquals("vp_1", customState.activeVoiceId)
        assertFalse(customState.isSystem)
        assertFalse(customState.isLoading)
        assertTrue(customState.isPlaying)

        val emptyState = resolveActiveVoiceSelection(
            activeSystemVoice = null,
            activeCustomVoice = null,
            preview = VoicePreviewUiState(playingVoiceId = "vp_1"),
        )
        assertNull(emptyState.activeVoiceId)
        assertFalse(emptyState.isSystem)
        assertFalse(emptyState.isPlaying)
    }

    @Test
    fun `resolveVoicePreviewToggleAction stops matching active voice and starts others`() {
        assertEquals(
            VoicePreviewToggleAction.NONE,
            resolveVoicePreviewToggleAction(null, VoicePreviewUiState()),
        )
        assertEquals(
            VoicePreviewToggleAction.STOP,
            resolveVoicePreviewToggleAction("vp_1", VoicePreviewUiState(loadingVoiceId = "vp_1")),
        )
        assertEquals(
            VoicePreviewToggleAction.STOP,
            resolveVoicePreviewToggleAction("vp_1", VoicePreviewUiState(playingVoiceId = "vp_1")),
        )
        assertEquals(
            VoicePreviewToggleAction.START,
            resolveVoicePreviewToggleAction("vp_2", VoicePreviewUiState(playingVoiceId = "vp_1")),
        )
    }

    @Test
    fun `clampCustomPreviewInput enforces 120-char bound and status label formats speed and phase`() {
        val prev = "原始试听文本"
        val valid = "a".repeat(120)
        val tooLong = "a".repeat(121)
        assertEquals(valid, clampCustomPreviewInput(prev, valid))
        assertEquals(prev, clampCustomPreviewInput(prev, tooLong))

        assertEquals(
            "正在以 1.2x 语速试听...",
            formatCustomPreviewStatusLabel("晓晓", 1.2f, activeLoading = false, activePlaying = true),
        )
        assertEquals(
            "正在合成试听音频...",
            formatCustomPreviewStatusLabel("晓晓", 1.2f, activeLoading = true, activePlaying = false),
        )
        assertEquals(
            "当前：晓晓 · 1.0x",
            formatCustomPreviewStatusLabel("晓晓", 1.0f, activeLoading = false, activePlaying = false),
        )
    }
}
