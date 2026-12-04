package com.chiwanpark.loom.ui

import com.chiwanpark.loom.core.ChangeKind
import com.chiwanpark.loom.core.GitChange
import com.chiwanpark.loom.core.GitChanges
import com.chiwanpark.loom.core.SessionChange
import org.junit.Assert.assertEquals
import org.junit.Test

class DiffPagesTest {
    private val git = GitChanges(
        repository = true,
        branch = "main",
        files = listOf(
            GitChange("a.rs", null, ChangeKind.MODIFIED, 1u, 0u, false, null),
            GitChange("b.rs", "old.rs", ChangeKind.RENAMED, 0u, 0u, false, null),
            GitChange("c.rs", null, ChangeKind.ADDED, 3u, 0u, false, null),
        ),
        truncated = false,
    )

    @Test
    fun opensOnTheFileThatWasTapped() {
        val (pages, start) = diffPages(gitDiffTargets(git), "b.rs", "old.rs")
        assertEquals(listOf("a.rs", "b.rs", "c.rs"), pages.map { it.path })
        assertEquals(1, start)
        assertEquals("old.rs", pages[start].oldPath)
    }

    @Test
    fun showsOnlyTheFileWhenTheListLacksIt() {
        val (pages, start) = diffPages(gitDiffTargets(git), "gone.rs", null)
        assertEquals(listOf(DiffTarget("gone.rs", null, "gone.rs")), pages)
        assertEquals(0, start)
        assertEquals(1, diffPages(null, "a.rs", null).first.size)
    }

    @Test
    fun sessionFilesShowTheirWorkspacePath() {
        val targets = sessionDiffTargets(listOf(SessionChange("/workspaces/w/a.rs", "a.rs", false, 1u, 1u)))
        assertEquals(DiffTarget("/workspaces/w/a.rs", null, "a.rs"), targets.single())
    }

    @Test
    fun totalsCountFilesAndLines() {
        assertEquals("1 file", ChangeTotals(1, 1u, 0u).label())
        assertEquals("3 files", ChangeTotals(3, 4u, 0u).label())
        assertEquals("500+ files", ChangeTotals(500, 0u, 0u, truncated = true).label())
    }
}
