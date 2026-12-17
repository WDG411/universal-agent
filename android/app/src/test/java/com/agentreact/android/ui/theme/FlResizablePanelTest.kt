package com.agentreact.android.ui.theme

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class FlResizablePanelTest {

    @Test
    fun resolveBoundsClampsMaxHeightByScreenFractionAndKeepsValidOrdering() {
        val normal = FlResizablePanelPolicy.resolveBounds(
            minHeightDp = 140f,
            defaultHeightDp = 260f,
            maxHeightDp = 500f,
            screenHeightDp = 840f,
            maxScreenHeightFraction = 0.60f,
        )
        assertEquals(140f, normal.minDp, 0.01f)
        assertEquals(260f, normal.defaultDp, 0.01f)
        assertEquals(500f, normal.maxDp, 0.01f)

        val compactLandscape = FlResizablePanelPolicy.resolveBounds(
            minHeightDp = 140f,
            defaultHeightDp = 320f,
            maxHeightDp = 520f,
            screenHeightDp = 390f,
            maxScreenHeightFraction = 0.60f,
        )
        assertEquals(140f, compactLandscape.minDp, 0.01f)
        assertEquals(234f, compactLandscape.maxDp, 0.01f)
        assertEquals(234f, compactLandscape.defaultDp, 0.01f)
    }

    @Test
    fun dragDeltaAndQuickToggleStayWithinBounds() {
        val bounds = FlResizablePanelPolicy.resolveBounds(
            minHeightDp = 120f,
            defaultHeightDp = 240f,
            maxHeightDp = 460f,
            screenHeightDp = 900f,
        )

        assertEquals(120f, FlResizablePanelPolicy.applyDragDelta(140f, -80f, bounds), 0.01f)
        assertEquals(460f, FlResizablePanelPolicy.applyDragDelta(430f, 120f, bounds), 0.01f)
        assertEquals(285f, FlResizablePanelPolicy.applyDragDelta(240f, 45f, bounds), 0.01f)

        assertFalse(FlResizablePanelPolicy.isNearMax(240f, bounds))
        assertEquals(460f, FlResizablePanelPolicy.toggleQuickHeight(240f, bounds), 0.01f)

        assertTrue(FlResizablePanelPolicy.isNearMax(442f, bounds))
        assertEquals(240f, FlResizablePanelPolicy.toggleQuickHeight(442f, bounds), 0.01f)
    }
}
