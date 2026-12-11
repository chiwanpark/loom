package com.chiwanpark.loom.ui

import com.chiwanpark.loom.ui.components.NumberRange
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class DirectoryPickerTest {
    @Test
    fun aPathInTheWorkspaceIsRelative() {
        assertEquals("", relativeTo("/workspaces", "/workspaces"))
        assertEquals("loom", relativeTo("/workspaces/", "/workspaces/loom/"))
        assertEquals("loom/crates", relativeTo("/workspaces", "/workspaces/loom/crates"))
        assertNull(relativeTo("/workspaces", "/workspaces2"))
        assertNull(relativeTo("/workspaces", "/home/dev"))
        assertEquals("loom", relativeTo("/workspaces", "loom/"))
        assertEquals("/workspaces", workspacePath("/workspaces", ""))
        assertEquals("/workspaces/loom", workspacePath("/workspaces/", "loom"))
    }

    @Test
    fun aNumberStepsInItsRange() {
        val memory = NumberRange(min = 1.0, max = 16.0, decimals = true)
        assertEquals("5", memory.stepped("4", 1))
        assertEquals("1.5", memory.stepped("0.5", 1))
        assertEquals("16", memory.stepped("15.5", 1))
        assertEquals("1", memory.stepped("1.5", -1))
        assertEquals("1", memory.stepped("", 1))
        assertTrue(memory.accepts("0.5"))
        assertFalse(memory.accepts("1.2.3"))
        assertFalse(memory.accepts("4 GiB"))
        assertFalse(NumberRange(min = 1.0).accepts("1.5"))
    }
}
