package com.chiwanpark.loom.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.chiwanpark.loom.core.SessionSummary
import com.chiwanpark.loom.ui.components.IconAction
import com.chiwanpark.loom.ui.components.LoomSheet
import com.chiwanpark.loom.ui.components.SheetTitle

data class SwitcherTerminal(val number: Int, val title: String)

@Composable
fun SessionSwitcherSheet(
    title: String,
    subtitle: String?,
    sessions: List<SessionSummary>,
    terminals: List<SwitcherTerminal>,
    selectedSession: String?,
    selectedTerminal: Int?,
    notesSelected: Boolean,
    onSession: (String) -> Unit,
    onTerminal: (Int) -> Unit,
    onNotes: () -> Unit,
    onArchive: (String) -> Unit,
    onNewSession: () -> Unit,
    onNewTerminal: () -> Unit,
    onResume: () -> Unit,
    onDismiss: () -> Unit,
) {
    LoomSheet(onDismiss) {
        SwitcherContent(
            title,
            subtitle,
            sessions,
            terminals,
            selectedSession,
            selectedTerminal,
            notesSelected,
            onSession = { onDismiss(); onSession(it) },
            onTerminal = { onDismiss(); onTerminal(it) },
            onNotes = { onDismiss(); onNotes() },
            onArchive = onArchive,
            onNewSession = { onDismiss(); onNewSession() },
            onNewTerminal = { onDismiss(); onNewTerminal() },
            onResume = { onDismiss(); onResume() },
        )
    }
}

@Composable
internal fun ColumnScope.SwitcherContent(
    title: String,
    subtitle: String?,
    sessions: List<SessionSummary>,
    terminals: List<SwitcherTerminal>,
    selectedSession: String?,
    selectedTerminal: Int?,
    notesSelected: Boolean,
    onSession: (String) -> Unit,
    onTerminal: (Int) -> Unit,
    onNotes: () -> Unit,
    onArchive: (String) -> Unit,
    onNewSession: () -> Unit,
    onNewTerminal: () -> Unit,
    onResume: () -> Unit,
) {
    SheetTitle(title, subtitle)
    Column(Modifier.fillMaxWidth().weight(1f, fill = false).verticalScroll(rememberScrollState())) {
        if (sessions.isNotEmpty()) {
            SwitcherLabel("Sessions")
            for (session in sessions) {
                SwitcherRow(
                    selected = session.id == selectedSession,
                    onClick = { onSession(session.id) },
                    leading = { SessionStatusIcon(session.status) },
                    title = session.title,
                    detail = listOfNotNull(
                        statusLabel(session.status),
                        session.model?.substringAfter('/'),
                    ).joinToString(" · "),
                    trailing = {
                        IconAction(LoomIcons.Archive, "Archive ${session.title}", { onArchive(session.id) }, iconSize = 18.dp)
                    },
                )
            }
        }
        if (terminals.isNotEmpty()) {
            SwitcherLabel("Terminals")
            for (terminal in terminals) {
                SwitcherRow(
                    selected = terminal.number == selectedTerminal,
                    onClick = { onTerminal(terminal.number) },
                    leading = {
                        LoomIcon(LoomIcons.Terminal, null, size = 20.dp, tint = MaterialTheme.colorScheme.onSurfaceVariant)
                    },
                    title = terminal.title,
                    detail = null,
                )
            }
        }
        SwitcherLabel("Agent")
        SwitcherRow(
            selected = notesSelected,
            onClick = onNotes,
            leading = {
                LoomIcon(LoomIcons.Notes, null, size = 20.dp, tint = MaterialTheme.colorScheme.onSurfaceVariant)
            },
            title = "Notes",
            detail = "All sessions in the directory share them",
        )
        SwitcherLabel("New")
        SwitcherAction(LoomIcons.MessageSquarePlus, "New session", onNewSession)
        SwitcherAction(LoomIcons.Terminal, "New terminal", onNewTerminal)
        SwitcherAction(LoomIcons.ArchiveRestore, "Resume a session", onResume)
    }
}

@Composable
private fun SwitcherLabel(text: String) {
    Text(
        text,
        style = MaterialTheme.typography.labelLarge,
        color = MaterialTheme.colorScheme.primary,
        modifier = Modifier.padding(start = 20.dp, end = 20.dp, top = 12.dp, bottom = 4.dp),
    )
}

@Composable
private fun SwitcherRow(
    selected: Boolean,
    onClick: () -> Unit,
    leading: @Composable () -> Unit,
    title: String,
    detail: String?,
    trailing: (@Composable () -> Unit)? = null,
) {
    val scheme = MaterialTheme.colorScheme
    Row(
        Modifier
            .fillMaxWidth()
            .padding(horizontal = 8.dp, vertical = 1.dp)
            .clip(LoomShapes.medium)
            .background(if (selected) scheme.secondaryContainer else Color.Transparent)
            .clickable(onClick = onClick)
            .semantics { this.selected = selected }
            .heightIn(min = 56.dp)
            .padding(start = 12.dp, end = 4.dp, top = 6.dp, bottom = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Box(Modifier.size(24.dp), contentAlignment = Alignment.Center) { leading() }
        Column(Modifier.weight(1f).padding(vertical = 2.dp)) {
            Text(
                title,
                style = MaterialTheme.typography.bodyLarge,
                color = if (selected) scheme.onSecondaryContainer else scheme.onSurface,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            if (detail != null) {
                Text(
                    detail,
                    style = MaterialTheme.typography.bodySmall,
                    color = if (selected) scheme.onSecondaryContainer else scheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
        trailing?.invoke()
    }
}

@Composable
private fun SwitcherAction(icon: Int, text: String, onClick: () -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .padding(horizontal = 8.dp, vertical = 1.dp)
            .clip(LoomShapes.medium)
            .clickable(onClick = onClick)
            .heightIn(min = 48.dp)
            .padding(horizontal = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Box(Modifier.size(24.dp), contentAlignment = Alignment.Center) {
            LoomIcon(icon, null, size = 20.dp, tint = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        Text(text, style = MaterialTheme.typography.bodyLarge)
    }
}
