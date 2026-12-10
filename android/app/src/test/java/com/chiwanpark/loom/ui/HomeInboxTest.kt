package com.chiwanpark.loom.ui

import com.chiwanpark.loom.core.CodespaceSession
import com.chiwanpark.loom.core.Reasoning
import com.chiwanpark.loom.core.SessionStatus
import com.chiwanpark.loom.core.SessionSummary
import org.junit.Assert.assertEquals
import org.junit.Test

class HomeInboxTest {
    private fun session(
        id: String,
        status: SessionStatus,
        updatedAt: ULong,
        archived: Boolean = false,
        instance: String? = "agent",
    ) = CodespaceSession(
        codespace = "cs",
        environment = "loom",
        name = "main",
        instance = instance,
        session = SessionSummary(id, id, null, Reasoning.MEDIUM, status, archived, 0u, "/workspaces"),
        updatedAt = updatedAt,
    )

    @Test
    fun listsApprovalsFirstThenTheNewestCompleted() {
        val entries = inboxEntries(
            listOf(
                "o" to session("old", SessionStatus.COMPLETED, 10u),
                "o" to session("idle", SessionStatus.IDLE, 50u),
                "o" to session("new", SessionStatus.COMPLETED, 30u),
                "o" to session("ask", SessionStatus.WAITING_APPROVAL, 5u),
                "o" to session("busy", SessionStatus.RUNNING_TOOL, 60u),
            ),
        )
        assertEquals(listOf("ask", "new", "old"), entries.map { it.session.session.id })
    }

    @Test
    fun skipsArchivedSessionsAndCodespacesWithoutAnAgent() {
        val entries = inboxEntries(
            listOf(
                "o" to session("archived", SessionStatus.COMPLETED, 10u, archived = true),
                "o" to session("starting", SessionStatus.WAITING_APPROVAL, 10u, instance = null),
            ),
        )
        assertEquals(emptyList<InboxEntry>(), entries)
    }
}
