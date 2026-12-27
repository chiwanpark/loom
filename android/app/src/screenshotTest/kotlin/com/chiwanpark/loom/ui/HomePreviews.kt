package com.chiwanpark.loom.ui

import android.content.res.Configuration
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import com.android.tools.screenshot.PreviewTest
import com.chiwanpark.loom.core.CodespaceSession
import com.chiwanpark.loom.core.Codespace
import com.chiwanpark.loom.core.CodespaceActivity
import com.chiwanpark.loom.core.CodespaceStatus
import com.chiwanpark.loom.core.Reasoning
import com.chiwanpark.loom.core.SessionStatus
import com.chiwanpark.loom.core.SessionSummary
import com.chiwanpark.loom.ui.components.Choice
import com.chiwanpark.loom.ui.components.ChoiceChips
import com.chiwanpark.loom.ui.components.SheetHandle

private fun summary(id: String, title: String, status: SessionStatus, model: String = "anthropic/claude-opus-4-5") =
    SessionSummary(id, title, model, Reasoning.HIGH, status, false, 0u, "/workspaces")

private fun codespaceSession(
    id: String,
    title: String,
    status: SessionStatus,
    workspace: String,
    branch: String,
    updatedAt: ULong,
) = CodespaceSession("cs-$id", workspace, branch, "agent-$id", summary(id, title, status), updatedAt)

private val sampleInbox = inboxEntries(
    listOf(
        "home" to codespaceSession("a", "Fix the flaky shell test", SessionStatus.WAITING_APPROVAL, "loom", "fix/shell", 900u),
        "home" to codespaceSession("b", "Add the jobs panel", SessionStatus.COMPLETED, "loom", "feature/jobs", 600u),
        "home" to codespaceSession("c", "Update the docs for the inbox", SessionStatus.COMPLETED, "site", "docs/inbox", 100u),
    ),
)

private val previewAge: (ULong) -> String = { then ->
    when (val minutes = (1000u - then) / 60u) {
        0uL -> "just now"
        else -> "$minutes min ago"
    }
}

private fun codespace(id: String, branch: String, activity: CodespaceActivity?) = Codespace(
    id = id,
    environment = "loom",
    name = branch,
    host = "devbox",
    preset = null,
    status = CodespaceStatus.READY,
    state = "Ready",
    cpus = 4u,
    memory = "8 GiB",
    step = null,
    error = null,
    sessions = 1u,
    title = branch,
    detail = "1 session · 4 CPUs · 8 GiB",
    activity = activity,
    instance = "agent-$id",
    createdAt = 0u,
    stoppable = true,
    stopAt = null,
    deleteAt = null,
)

@Composable
private fun Home() {
    Column(Modifier.fillMaxSize()) {
        LoomTopBar("Loom")
        LazyColumn(Modifier.fillMaxSize()) {
            inboxItems(sampleInbox, showOracle = false, age = previewAge, onOpen = {})
            item { GroupHeader("loom") }
            for ((id, branch, activity) in listOf(
                Triple("a", "fix/shell", CodespaceActivity.NEEDS_APPROVAL),
                Triple("b", "feature/jobs", CodespaceActivity.COMPLETED),
            )) {
                item {
                    CodespaceRow(codespace(id, branch, activity), branch, null, 0, {}, {}, {}, {}, {}, {}, {})
                    HorizontalDivider()
                }
            }
        }
    }
}

@PreviewTest
@Preview(name = "Home, light", widthDp = 392, heightDp = 560, showBackground = true)
@Composable
fun HomeLight() = PreviewTheme(dark = false) { Home() }

@PreviewTest
@Preview(
    name = "Home, dark",
    widthDp = 392,
    heightDp = 560,
    showBackground = true,
    uiMode = Configuration.UI_MODE_NIGHT_YES,
)
@Composable
fun HomeDark() = PreviewTheme(dark = true) { Home() }

@Composable
private fun SwitcherOverCodespace() {
    Box(Modifier.fillMaxSize()) {
        Column(Modifier.fillMaxSize()) {
            LoomTopBar(
                "Fix the flaky shell test",
                subtitle = "loom · fix/shell",
                onBack = {},
                onTitle = {},
                titleBadge = true,
            )
            HorizontalDivider()
        }
        Box(Modifier.matchParentSize().background(Color.Black.copy(alpha = 0.32f)))
        Surface(
            modifier = Modifier.align(Alignment.BottomCenter).fillMaxWidth(),
            shape = RoundedCornerShape(topStart = 28.dp, topEnd = 28.dp),
            color = MaterialTheme.colorScheme.surfaceContainerLow,
        ) {
            Column(Modifier.padding(bottom = 12.dp)) {
                SheetHandle()
                SwitcherContent(
                    title = "loom · fix/shell",
                    subtitle = "home · server-1",
                    sessions = listOf(
                        summary("a", "Fix the flaky shell test", SessionStatus.IDLE),
                        summary("b", "Add the jobs panel", SessionStatus.WAITING_APPROVAL, "openai/gpt-5.1-codex"),
                        summary("c", "Profile the relay", SessionStatus.RUNNING_TOOL),
                    ),
                    terminals = listOf(SwitcherTerminal(1, "cargo test")),
                    selectedSession = "a",
                    selectedTerminal = null,
                    notesSelected = false,
                    onSession = {},
                    onTerminal = {},
                    onNotes = {},
                    onArchive = {},
                    onNewSession = {},
                    onNewTerminal = {},
                    onResume = {},
                )
            }
        }
    }
}

@PreviewTest
@Preview(name = "Session switcher, light", widthDp = 392, heightDp = 860, showBackground = true)
@Composable
fun SessionSwitcherLight() = PreviewTheme(dark = false) { SwitcherOverCodespace() }

@PreviewTest
@Preview(
    name = "Session switcher, dark",
    widthDp = 392,
    heightDp = 860,
    showBackground = true,
    uiMode = Configuration.UI_MODE_NIGHT_YES,
)
@Composable
fun SessionSwitcherDark() = PreviewTheme(dark = true) { SwitcherOverCodespace() }

@Composable
private fun ArchiveOverSwitcher(warning: String?) {
    SwitcherOverCodespace()
    ArchiveSessionDialog(warning, onArchive = {}, onDismiss = {})
}

@PreviewTest
@Preview(name = "Archive dialog, light", widthDp = 392, heightDp = 860, showBackground = true)
@Composable
fun ArchiveDialogLight() = PreviewTheme(dark = false) {
    ArchiveOverSwitcher("2 background jobs run in this session. Archiving the session stops them.")
}

@PreviewTest
@Preview(
    name = "Archive dialog, dark",
    widthDp = 392,
    heightDp = 860,
    showBackground = true,
    uiMode = Configuration.UI_MODE_NIGHT_YES,
)
@Composable
fun ArchiveDialogDark() = PreviewTheme(dark = true) {
    ArchiveOverSwitcher(null)
}

@PreviewTest
@Preview(name = "Changes panel", widthDp = 392, heightDp = 240, showBackground = true)
@Composable
fun PanelChipsLight() = PreviewTheme(dark = false) {
    Column(Modifier.background(MaterialTheme.colorScheme.surfaceContainerLow)) {
        SheetHandle()
        PanelChips(CodespacePanel.CHANGES, running = 2, onPanel = {})
        ChoiceChips(
            listOf(Choice("Uncommitted 7", LoomIcons.GitCompare), Choice("This session 3", LoomIcons.Bot)),
            selected = 1,
            onSelect = {},
        )
        ChangeSummary(ChangeTotals(3, 120u, 34u))
        Box(Modifier.weight(1f))
        DiffNavigator(page = 2, count = 7, onPage = {})
    }
}

@Composable
private fun TerminalControls() {
    Column(Modifier.background(MaterialTheme.colorScheme.surface)) {
        Box(Modifier.weight(1f))
        TerminalEnded("The shell exited with status 0.", onNew = {}, onClose = {})
        ExtraKeys(
            modifiers = StickyModifiers(ctrl = Sticky.ONCE, alt = Sticky.LOCKED),
            onCtrl = {}, onAlt = {}, onKey = {}, onText = {}, onInterrupt = {}, onPaste = {}, onKeyboard = {},
        )
    }
}

@PreviewTest
@Preview(name = "Terminal keys", widthDp = 392, heightDp = 160, showBackground = true)
@Composable
fun TerminalKeysLight() = PreviewTheme(dark = false) { TerminalControls() }

@PreviewTest
@Preview(name = "Terminal keys dark", widthDp = 392, heightDp = 160, showBackground = true)
@Composable
fun TerminalKeysDark() = PreviewTheme(dark = true) { TerminalControls() }
