package com.atlify.lytt

import com.atlify.core.AtlifyLog
import org.junit.Assert.assertTrue
import org.junit.Test

class LyttSmokeTest {
    @Test
    fun usesSharedAtlifyCoreLogger() {
        val out = AtlifyLog.redact("ticket atlify1_exampleTicket123456")
        assertTrue(out.contains("[REDACTED]"))
    }
}
