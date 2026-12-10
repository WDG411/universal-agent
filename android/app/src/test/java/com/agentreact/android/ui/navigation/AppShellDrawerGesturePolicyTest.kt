package com.agentreact.android.ui.navigation

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class AppShellDrawerGesturePolicyTest {

    @Test
    fun `chat page enables left drawer swipe when inspector and call are closed`() {
        assertTrue(
            shouldEnableNavigationDrawerGestures(
                callActive = false,
                activePage = WorkspacePage.CHAT,
                inspectorOpen = false,
                drawerOpenOrAnimating = false,
            ),
        )
    }

    @Test
    fun `chat page disables left drawer swipe when right inspector is open`() {
        assertFalse(
            shouldEnableNavigationDrawerGestures(
                callActive = false,
                activePage = WorkspacePage.CHAT,
                inspectorOpen = true,
                drawerOpenOrAnimating = false,
            ),
        )
    }

    @Test
    fun `active voice call always disables left drawer swipe`() {
        for (page in WorkspacePage.entries) {
            assertFalse(
                shouldEnableNavigationDrawerGestures(
                    callActive = true,
                    activePage = page,
                    inspectorOpen = false,
                    drawerOpenOrAnimating = false,
                ),
            )
            assertFalse(
                shouldEnableNavigationDrawerGestures(
                    callActive = true,
                    activePage = page,
                    inspectorOpen = false,
                    drawerOpenOrAnimating = true,
                ),
            )
        }
    }

    @Test
    fun `already open or animating left drawer keeps swipe enabled to allow swipe-to-close`() {
        for (page in WorkspacePage.entries) {
            assertTrue(
                shouldEnableNavigationDrawerGestures(
                    callActive = false,
                    activePage = page,
                    inspectorOpen = true,
                    drawerOpenOrAnimating = true,
                ),
            )
        }
    }

    @Test
    fun `secondary pages disable swipe-to-open while knowledge keeps it enabled`() {
        assertTrue(
            shouldEnableNavigationDrawerGestures(
                callActive = false,
                activePage = WorkspacePage.KNOWLEDGE,
                inspectorOpen = false,
                drawerOpenOrAnimating = false,
            ),
        )
        assertFalse(
            shouldEnableNavigationDrawerGestures(
                callActive = false,
                activePage = WorkspacePage.SETTINGS,
                inspectorOpen = false,
                drawerOpenOrAnimating = false,
            ),
        )
        assertFalse(
            shouldEnableNavigationDrawerGestures(
                callActive = false,
                activePage = WorkspacePage.CONSOLE,
                inspectorOpen = false,
                drawerOpenOrAnimating = false,
            ),
        )
    }
}
