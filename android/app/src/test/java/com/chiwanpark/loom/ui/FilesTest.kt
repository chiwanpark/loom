package com.chiwanpark.loom.ui

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class FilesTest {
    @Test
    fun theTemporaryDirectoryShowsOnlyAtTheTopOfAWorkspaceWithoutIt() {
        assertTrue(showsTemp("/workspaces", ""))
        assertTrue(showsTemp("/tmp/ws", ""))
        assertTrue(showsTemp(null, ""))
        assertFalse(showsTemp("/workspaces", "loom"))
        assertFalse(showsTemp("/tmp", ""))
        assertFalse(showsTemp("/", ""))
    }

    @Test
    fun aNameIsOnePartOfAPath() {
        assertTrue(isEntryName("src"))
        assertTrue(isEntryName(" .config "))
        for (name in listOf("", " ", ".", "..", "a/b", "/tmp")) assertFalse(name, isEntryName(name))
    }
}
