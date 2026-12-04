package com.chiwanpark.loom.ui

import com.chiwanpark.loom.ShownItem
import com.chiwanpark.loom.core.ConversationItem
import com.chiwanpark.loom.core.ToolArguments
import com.chiwanpark.loom.core.ToolState
import org.junit.Assert.assertEquals
import org.junit.Test

class ConversationRowsTest {
    private fun tool(
        key: Long,
        state: ToolState = ToolState.SUCCEEDED,
        name: String = "shell",
        diff: String? = null,
    ) = ShownItem(
        key,
        ConversationItem.Tool(
            callId = "call-$key",
            name = name,
            summary = "",
            label = name,
            arguments = ToolArguments.None,
            state = state,
            approvalReason = null,
            output = "",
            outputTruncated = false,
            result = null,
            diff = diff,
            isError = false,
            job = null,
        ),
    )

    private fun user(key: Long) = ShownItem(key, ConversationItem.User("hi", emptyList()))

    @Test
    fun groupsRunsOfFinishedTools() {
        val rows = conversationRows(listOf(user(1), tool(2), tool(3), tool(4), user(5), tool(6)))
        assertEquals(listOf(1L, 2L, 5L, 6L), rows.map { it.key })
        assertEquals(listOf(2L, 3L, 4L), (rows[1] as ConversationRow.Tools).tools.map { it.key })
        assertEquals(ConversationRow.Single::class, rows[3]::class)
    }

    @Test
    fun keepsUnfinishedToolsApart() {
        val rows = conversationRows(
            listOf(tool(1), tool(2), tool(3, ToolState.WAITING_APPROVAL), tool(4), tool(5, ToolState.RUNNING)),
        )
        assertEquals(listOf(1L, 3L, 4L, 5L), rows.map { it.key })
        assertEquals(ConversationRow.Tools::class, rows[0]::class)
        assertEquals(listOf(ConversationRow.Single::class), rows.drop(1).map { it::class }.distinct())
    }

    @Test
    fun countsDiffLinesWithoutHeaders() {
        assertEquals(DiffStat(2, 1), diffStat("--- a/x\n+++ b/x\n@@ -1 +1,2 @@\n-a\n+b\n+c\n d"))
    }

    @Test
    fun summarizesTools() {
        val tools = listOf(
            tool(1, name = "edit", diff = "-a\n+b"),
            tool(2, name = "shell", state = ToolState.FAILED),
            tool(3, name = "edit", diff = "+c"),
        ).map { it.item as ConversationItem.Tool }
        val summary = toolsSummary(tools)
        assertEquals(3, summary.count)
        assertEquals(listOf("edit" to 2, "shell" to 1), summary.names)
        assertEquals(DiffStat(2, 1), summary.diff)
        assertEquals(1, summary.failed)
    }
}
