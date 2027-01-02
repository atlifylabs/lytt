package com.atlify.lytt

import org.junit.Assert.*
import org.junit.Test

class AudioPolicyTest {
    @Test fun quotasUseDecimalBytesAndKeepExistingLimits() {
        val plan = DevicePlan("example", 1, false, 1024, false, false, "")
        assertEquals(1_073_741_824L, plan.bytes)
        val options = DevicePlan.limits.map { plan.copy(limit = it) }
        assertEquals(options.size, options.map { it.label }.distinct().size)
        assertEquals(250_000_000L, options.first().bytes)
        assertEquals(3_000_000_000L, options.single { it.label == "3 GB" }.bytes)
        assertEquals(100_000_000_000L, options.last().bytes)
    }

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
