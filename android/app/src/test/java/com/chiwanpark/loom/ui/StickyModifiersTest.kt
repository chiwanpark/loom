package com.chiwanpark.loom.ui

import com.chiwanpark.loom.core.KeyModifiers
import org.junit.Assert.assertEquals
import org.junit.Test

class StickyModifiersTest {
    @Test
    fun tapsCycleThroughOnceAndLocked() {
        assertEquals(Sticky.ONCE, Sticky.OFF.tapped())
        assertEquals(Sticky.LOCKED, Sticky.ONCE.tapped())
        assertEquals(Sticky.OFF, Sticky.LOCKED.tapped())
    }

    @Test
    fun onceLastsForOneKeyAndLockedStays() {
        val armed = StickyModifiers(ctrl = Sticky.ONCE, alt = Sticky.LOCKED)
        assertEquals(KeyModifiers(ctrl = true, alt = true, shift = false), armed.keys)
        val after = armed.used()
        assertEquals(StickyModifiers(ctrl = Sticky.OFF, alt = Sticky.LOCKED), after)
        assertEquals(KeyModifiers(ctrl = false, alt = true, shift = false), after.keys)
        assertEquals(after, after.used())
    }
}
