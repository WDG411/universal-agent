package com.agentreact.android.core.audio

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class NativeAudioEngineTest {

    @Test
    fun `softPause performs 30ms fade-out while preserving PCM queue and resumePlayback fades back in`() {
        val gainHistory = mutableListOf<Float>()
        val engine = NativeAudioEngine(
            initialSampleRateHz = 24_000,
            onGainChanged = { gainHistory += it },
        )

        assertEquals(720, engine.fadeSamplesForMs(30))
        val epochBefore = engine.playbackEpoch
        assertTrue(engine.enqueuePcm(ShortArray(1000) { 10_000.toShort() }))
        assertTrue(engine.enqueuePcm(ShortArray(1000) { 10_000.toShort() }))
        assertEquals(PlaybackState.PLAYING, engine.currentState())
        assertEquals(2, engine.queuedFrameCount())
        assertEquals(2_000, engine.queuedSampleCount())

        // 第一阶段：soft_pause（30ms 平滑淡出，暂停推流但不清空 PCM 队列、不递增 epoch）
        engine.softPause(fadeOutMs = 30)
        assertEquals(PlaybackState.SOFT_PAUSED, engine.currentState())
        assertEquals(epochBefore, engine.playbackEpoch)
        assertEquals(2, engine.queuedFrameCount())

        // 渲染前半段淡出（360 样本 = 15ms）：增益应平滑下降至约 0.5
        val fadeHalf = engine.renderNextSamples(360)
        assertNotNull(fadeHalf)
        assertEquals(360, fadeHalf!!.size)
        assertEquals(0.5f, engine.currentGain(), 0.02f)
        assertTrue("First sample should be louder than last sample in fade-out", fadeHalf.first() > fadeHalf.last())

        // 渲染后半段淡出（360 样本）：增益平滑归零
        val fadeTail = engine.renderNextSamples(360)
        assertNotNull(fadeTail)
        assertEquals(0f, engine.currentGain(), 0.001f)
        assertEquals(0.toShort(), fadeTail!!.last())

        // 淡出完成后继续拉流返回 null（暂停推流），但缓冲队列保持原样未清空
        assertNull(engine.renderNextSamples(240))
        assertEquals(2, engine.queuedFrameCount())
        assertEquals(2_000, engine.queuedSampleCount())

        // 误触回退：resume_playback 平滑淡入恢复，继续播放保留的 PCM 队列
        engine.resumePlayback(fadeInMs = 30)
        assertEquals(PlaybackState.PLAYING, engine.currentState())
        assertEquals(epochBefore, engine.playbackEpoch)

        val resumedFadeIn = engine.renderNextSamples(720)
        assertNotNull(resumedFadeIn)
        assertEquals(720, resumedFadeIn!!.size)
        assertEquals(1.0f, engine.currentGain(), 0.001f)
        assertTrue("Fade-in should ramp from quiet to full volume", resumedFadeIn.first() < resumedFadeIn.last())
        assertEquals(1_280, engine.queuedSampleCount())

        val remainder = engine.renderNextSamples(1_280)
        assertNotNull(remainder)
        assertEquals(1_280, remainder!!.size)
        assertEquals(10_000.toShort(), remainder.last())
        assertEquals(0, engine.queuedSampleCount())
        assertTrue(gainHistory.isNotEmpty())
    }

    @Test
    fun `hardCancel clears PCM queue, increments playbackEpoch, and drops stale frames`() {
        val engine = NativeAudioEngine(initialSampleRateHz = 24_000)
        val initialEpoch = engine.playbackEpoch
        assertTrue(engine.enqueuePcm(ShortArray(480) { 8_000.toShort() }, epoch = initialEpoch))
        engine.softPause(fadeOutMs = 30)
        assertEquals(PlaybackState.SOFT_PAUSED, engine.currentState())
        assertEquals(1, engine.queuedFrameCount())

        // 第二阶段：hard_cancel 立即清空 PCM 队列并递增 playbackEpoch
        val nextEpoch = engine.hardCancel()
        assertEquals(initialEpoch + 1L, nextEpoch)
        assertEquals(nextEpoch, engine.playbackEpoch)
        assertEquals(PlaybackState.STOPPED, engine.currentState())
        assertEquals(0, engine.queuedFrameCount())
        assertEquals(0, engine.queuedSampleCount())
        assertEquals(1.0f, engine.currentGain(), 0.001f)
        assertNull(engine.renderNextSamples(240))

        // 旧 epoch 的迟到音频帧必须被静默丢弃
        assertFalse(engine.enqueuePcm(ShortArray(480) { 5_000.toShort() }, epoch = initialEpoch))
        assertEquals(0, engine.queuedFrameCount())

        // 新 epoch 的音频帧正常入队与播放
        assertTrue(engine.enqueuePcm(ShortArray(240) { 6_000.toShort() }, epoch = nextEpoch))
        assertEquals(PlaybackState.PLAYING, engine.currentState())
        val rendered = engine.renderNextSamples(240)
        assertNotNull(rendered)
        assertEquals(6_000.toShort(), rendered!![0])
    }
}
