package com.agentreact.android.data.repository

import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.VoiceConfiguration
import com.agentreact.android.core.network.VoiceModelOption
import com.agentreact.android.core.network.VoiceProfile
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class VoiceConfigRepositoryTest {

    private val sampleConfig = VoiceConfiguration(
        asrModels = listOf(
            VoiceModelOption(id = "local:sensevoice-small", label = "SenseVoice"),
            VoiceModelOption(id = "cloud:whisper", label = "Whisper"),
        ),
        systemVoices = listOf(
            VoiceModelOption(id = "local:edge-tts:zh-CN-XiaoxiaoNeural", label = "晓晓"),
            VoiceModelOption(id = "local:edge-tts:zh-CN-YunxiNeural", label = "云希"),
        ),
        voices = listOf(
            VoiceProfile(id = "custom-ready", modelId = "qwen3-tts", name = "我的音色", status = "ready", isLocal = true),
            VoiceProfile(id = "custom-pending", modelId = "qwen3-tts", name = "克隆中音色", status = "pending", isLocal = true),
        ),
    )

    @Test
    fun `valid system and custom ready voices pass validation with null reason`() {
        val sysPrefs = AppPreferences(
            selectedAsrId = "local:sensevoice-small",
            selectedVoiceId = "local:edge-tts:zh-CN-XiaoxiaoNeural",
            selectedVoiceIsSystem = true,
        )
        val sysValidation = VoiceConfigRepository.validateSelection(sampleConfig, sysPrefs)
        assertNull(sysValidation.reconciledAsrId)
        assertNull(sysValidation.selectedVoiceUnavailableReason)

        val customPrefs = AppPreferences(
            selectedAsrId = "local:sensevoice-small",
            selectedVoiceId = "custom-ready",
            selectedVoiceIsSystem = false,
        )
        val customValidation = VoiceConfigRepository.validateSelection(sampleConfig, customPrefs)
        assertNull(customValidation.reconciledAsrId)
        assertNull(customValidation.selectedVoiceUnavailableReason)
    }

    @Test
    fun `pending or missing custom voice returns unavailable reason without mutating preferences`() {
        val pendingPrefs = AppPreferences(
            selectedAsrId = "local:sensevoice-small",
            selectedVoiceId = "custom-pending",
            selectedVoiceIsSystem = false,
        )
        val pendingValidation = VoiceConfigRepository.validateSelection(sampleConfig, pendingPrefs)
        assertNotNull(pendingValidation.selectedVoiceUnavailableReason)
        assertTrue(pendingValidation.selectedVoiceUnavailableReason!!.contains("克隆中音色"))
        assertTrue(pendingValidation.selectedVoiceUnavailableReason!!.contains("pending"))
        // 绝不静默改写偏好对象
        assertEquals("custom-pending", pendingPrefs.selectedVoiceId)
        assertEquals(false, pendingPrefs.selectedVoiceIsSystem)

        val missingPrefs = AppPreferences(
            selectedAsrId = "unknown-asr",
            selectedVoiceId = "deleted-voice",
            selectedVoiceIsSystem = false,
        )
        val missingValidation = VoiceConfigRepository.validateSelection(sampleConfig, missingPrefs)
        assertEquals("local:sensevoice-small", missingValidation.reconciledAsrId)
        assertNotNull(missingValidation.selectedVoiceUnavailableReason)
        assertEquals("deleted-voice", missingPrefs.selectedVoiceId)
        assertEquals(false, missingPrefs.selectedVoiceIsSystem)
    }

    @Test
    fun `missing system voice returns unavailable reason`() {
        val prefs = AppPreferences(
            selectedAsrId = "local:sensevoice-small",
            selectedVoiceId = "local:edge-tts:removed-voice",
            selectedVoiceIsSystem = true,
        )
        val reason = VoiceConfigRepository.validateSelectedVoice(sampleConfig, prefs)
        assertNotNull(reason)
        assertTrue(reason!!.contains("系统音色"))
    }
}
