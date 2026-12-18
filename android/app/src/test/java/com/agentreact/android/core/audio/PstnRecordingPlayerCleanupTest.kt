package com.agentreact.android.core.audio

import java.io.IOException
import kotlinx.coroutines.CancellationException
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test

class PstnRecordingPlayerCleanupTest {
    @Test
    fun happyPathReturnsResultWithoutReleasingOrDeletingCache() {
        var released = false
        var deleted = false

        val duration = executePrepareWithCleanup(
            onReleasePlayer = { released = true },
            onDeleteCorruptCache = { deleted = true },
        ) {
            12_345L
        }

        assertEquals(12_345L, duration)
        assertFalse(released)
        assertFalse(deleted)
    }

    @Test
    fun cancellationReleasesPlayerPreservesValidCacheAndRethrows() {
        var released = false
        var deleted = false

        try {
            executePrepareWithCleanup(
                onReleasePlayer = { released = true },
                onDeleteCorruptCache = { deleted = true },
            ) {
                throw CancellationException("user switched track")
            }
            fail("Expected CancellationException to be rethrown")
        } catch (err: CancellationException) {
            assertEquals("user switched track", err.message)
        }

        assertTrue(released)
        assertFalse("Cancellation must NOT delete valid cached recording", deleted)
    }

    @Test
    fun decodeErrorReleasesPlayerDeletesCorruptCacheAndRethrows() {
        var released = false
        var deleted = false

        try {
            executePrepareWithCleanup(
                onReleasePlayer = {
                    released = true
                    throw IllegalStateException("release warning")
                },
                onDeleteCorruptCache = { deleted = true },
            ) {
                throw IOException("corrupt m4a container")
            }
            fail("Expected IOException to be rethrown")
        } catch (err: IOException) {
            assertEquals("corrupt m4a container", err.message)
        }

        assertTrue(released)
        assertTrue("Non-cancellation failure must delete corrupt cached recording", deleted)
    }
}
