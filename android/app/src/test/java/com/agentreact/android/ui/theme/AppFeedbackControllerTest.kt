package com.agentreact.android.ui.theme

import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class AppFeedbackControllerTest {

    @Test
    fun `showSuccess displays trimmed message and auto-dismisses after short duration`() = runTest {
        val controller = AppFeedbackController(backgroundScope)

        controller.showSuccess("  已保存「顺丰张师傅」至常用通讯录  ")
        val msg = controller.currentMessage
        assertNotNull(msg)
        assertEquals("已保存「顺丰张师傅」至常用通讯录", msg?.message)
        assertEquals(AppFeedbackTone.SUCCESS, msg?.tone)
        assertFalse(msg?.dismissible ?: true)

        advanceTimeBy(AppFeedbackMessage.DEFAULT_SHORT_DURATION_MS - 100L)
        runCurrent()
        assertNotNull(controller.currentMessage)

        advanceTimeBy(150L)
        runCurrent()
        assertNull(controller.currentMessage)
    }

    @Test
    fun `blank message is ignored and newer message cancels previous auto-dismiss timer`() = runTest {
        val controller = AppFeedbackController(backgroundScope)

        controller.showInfo("   ")
        assertNull(controller.currentMessage)

        controller.showSuccess("第一条提示")
        advanceTimeBy(AppFeedbackMessage.DEFAULT_SHORT_DURATION_MS - 400L)
        runCurrent()

        controller.showError("保存失败，请重试")
        assertEquals(AppFeedbackTone.ERROR, controller.currentMessage?.tone)
        assertTrue(controller.currentMessage?.dismissible == true)

        advanceTimeBy(1_000L)
        runCurrent()
        assertEquals("保存失败，请重试", controller.currentMessage?.message)

        advanceTimeBy(AppFeedbackMessage.DEFAULT_LONG_DURATION_MS)
        runCurrent()
        assertNull(controller.currentMessage)
    }

    @Test
    fun `performAction invokes callback and dismisses active message`() = runTest {
        val controller = AppFeedbackController(backgroundScope)
        var actionClicks = 0

        controller.showInfo(
            message = "已暂存代打草稿，下次打开可继续填写",
            actionLabel = "继续填写",
            onAction = { actionClicks += 1 },
        )
        val msg = checkNotNull(controller.currentMessage)
        assertEquals("继续填写", msg.actionLabel)
        assertEquals(AppFeedbackMessage.DEFAULT_LONG_DURATION_MS, msg.durationMs)

        controller.performAction(msg.id)
        assertEquals(1, actionClicks)
        assertNull(controller.currentMessage)
    }

    @Test
    fun `host stack activates only topmost mounted window host`() = runTest {
        val controller = AppFeedbackController(backgroundScope)

        controller.registerHost("app_shell")
        assertTrue(controller.isActiveHost("app_shell"))

        controller.registerHost("contact_form_sheet")
        assertFalse(controller.isActiveHost("app_shell"))
        assertTrue(controller.isActiveHost("contact_form_sheet"))

        controller.unregisterHost("contact_form_sheet")
        assertTrue(controller.isActiveHost("app_shell"))
        assertFalse(controller.isActiveHost("contact_form_sheet"))
    }
}
