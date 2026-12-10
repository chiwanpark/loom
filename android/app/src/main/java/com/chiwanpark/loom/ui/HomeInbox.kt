package com.chiwanpark.loom.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.chiwanpark.loom.core.CodespaceSession
import com.chiwanpark.loom.core.SessionStatus

data class InboxEntry(val host: String, val instance: String, val session: CodespaceSession) {
    val waiting: Boolean get() = session.session.status == SessionStatus.WAITING_APPROVAL
}

fun inboxEntries(sessions: List<Pair<String, CodespaceSession>>): List<InboxEntry> =
    sessions
        .filter { (_, it) ->
            !it.session.archived &&
                (it.session.status == SessionStatus.WAITING_APPROVAL || it.session.status == SessionStatus.COMPLETED)
        }
        .mapNotNull { (host, it) -> it.instance?.let { instance -> InboxEntry(host, instance, it) } }
        .sortedWith(compareByDescending<InboxEntry> { it.waiting }.thenByDescending { it.session.updatedAt })

fun LazyListScope.inboxItems(
    entries: List<InboxEntry>,
    showOracle: Boolean,
    age: (ULong) -> String,
    onOpen: (InboxEntry) -> Unit,
) {
    if (entries.isEmpty()) return
    item(key = "inbox/header") { InboxHeader(entries.size) }
    for (entry in entries) {
        item(key = "inbox/${entry.host}/${entry.session.codespace}/${entry.session.session.id}") {
            InboxCard(entry, showOracle, age, onClick = { onOpen(entry) })
        }
    }
}

@Composable
private fun InboxHeader(count: Int) {
    Row(
        Modifier.fillMaxWidth().padding(start = LoomSpacing.edge, end = LoomSpacing.edge, top = 14.dp, bottom = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(
            "Needs you",
            style = MaterialTheme.typography.titleSmall,
            color = MaterialTheme.colorScheme.onSurface,
            modifier = Modifier.weight(1f),
        )
        Text(
            count.toString(),
            style = MaterialTheme.typography.labelMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

@Composable
fun InboxCard(entry: InboxEntry, showOracle: Boolean, age: (ULong) -> String, onClick: () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    val session = entry.session
    val waiting = entry.waiting
    val codespace = "${session.environment} / ${session.name}"
    val place = listOfNotNull(entry.host.takeIf { showOracle }, codespace).joinToString(" · ")
    val state = if (waiting) "Waiting for approval" else "Done ${age(session.updatedAt)}"
    Surface(
        onClick = onClick,
        shape = LoomShapes.large,
        color = if (waiting) LoomColors.attentionContainer else scheme.surfaceContainerHigh,
        contentColor = if (waiting) LoomColors.onAttentionContainer else scheme.onSurface,
        modifier = Modifier.fillMaxWidth().padding(horizontal = LoomSpacing.edge, vertical = 3.dp),
    ) {
        Row(
            Modifier.heightIn(min = 64.dp).padding(horizontal = LoomSpacing.edge, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            if (waiting) {
                LoomIcon(LoomIcons.TriangleAlert, null, size = 20.dp, tint = LoomColors.attention)
            } else {
                LoomIcon(LoomIcons.CircleCheck, null, size = 20.dp, tint = LoomColors.success)
            }
            Column(Modifier.weight(1f)) {
                Text(
                    session.session.title,
                    style = MaterialTheme.typography.bodyLarge,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    "$state · $place",
                    style = MaterialTheme.typography.bodySmall,
                    color = if (waiting) LoomColors.onAttentionContainer else scheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            LoomIcon(LoomIcons.ChevronRight, null, size = 18.dp, tint = scheme.onSurfaceVariant)
        }
    }
}
