package com.chiwanpark.loom.ui

import org.junit.Assert.assertEquals
import org.junit.Test

class ContextUsageTest {
    @Test
    fun formatsTokens() {
        assertEquals("950", formatTokens(950u))
        assertEquals("48K", formatTokens(48_200u))
        assertEquals("272K", formatTokens(272_000u))
        assertEquals("1M", formatTokens(1_000_000u))
        assertEquals("1.5M", formatTokens(1_500_000u))
    }

    @Test
    fun showsTheWindowWhenKnown() {
        assertEquals("48K / 1M", contextUsage(48_200u, 1_000_000u))
        assertEquals("12K context", contextUsage(12_400u, null))
    }
}
