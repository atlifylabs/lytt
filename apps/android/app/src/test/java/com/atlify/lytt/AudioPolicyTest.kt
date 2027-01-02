package com.atlify.lytt

import org.junit.Assert.*
import org.junit.Test

class AudioPolicyTest {
    @Test fun wifiOnlyExcludesMixedCellularAndUnknownRoutes() {
        assertTrue(AudioPolicy.localTransport(true, false, false))
        assertTrue(AudioPolicy.localTransport(false, true, false))
        assertFalse(AudioPolicy.localTransport(true, false, true))
        assertFalse(AudioPolicy.localTransport(false, false, true))
        assertFalse(AudioPolicy.localTransport(false, false, false))
    }

    @Test fun tapsAndTailProbesDoNotFillGapsInTheBuffer() {
        val first = StreamWindow("test", 450, 100).read(10)
        assertSame(first, first.read(90))
        val seek = first.read(449)
        assertEquals(listOf(4L, 0L), seek.parts)
        assertEquals(1f, seek.ranges().first().second)
        assertEquals(listOf(0L, 4L), seek.read(0).parts)
        assertEquals(listOf(1L, 0L), seek.read(0).read(180).parts)
    }
}
