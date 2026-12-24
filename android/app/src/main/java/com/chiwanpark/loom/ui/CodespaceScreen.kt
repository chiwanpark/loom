package com.chiwanpark.loom.ui

import android.content.ClipData
import android.content.ClipboardManager
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import com.chiwanpark.loom.AgentLink
import com.chiwanpark.loom.LinkState
import com.chiwanpark.loom.LoomApplication
import com.chiwanpark.loom.OracleLink
import com.chiwanpark.loom.Screen
import com.chiwanpark.loom.codespaceTitle
import com.chiwanpark.loom.core.Codespace
import com.chiwanpark.loom.core.JobsStop
import com.chiwanpark.loom.core.Loom
import com.chiwanpark.loom.core.SessionStatus
import com.chiwanpark.loom.core.jobsWarning
import com.chiwanpark.loom.userMessage
import kotlinx.coroutines.launch

private sealed interface CodespaceTab {
    val key: String

    data class Session(val id: String) : CodespaceTab {
        override val key: String get() = "s:$id"
    }

    data class Terminal(val number: Int) : CodespaceTab {
        override val key: String get() = "t:$number"
    }

    data object Notes : CodespaceTab {
        override val key: String get() = "notes"
    }
}

@Composable
fun CodespaceScreen(app: LoomApplication, loom: Loom, link: AgentLink, session: String?, terminal: Int?, notes: Boolean) {
    val scope = rememberCoroutineScope()
    val snackbar = remember { SnackbarHostState() }
    val context = LocalContext.current
    val clipboard = remember(context) { context.getSystemService(ClipboardManager::class.java) }
    val states = rememberSaveableStateHolder()
    val panelStates = rememberSaveableStateHolder()
    var switching by remember { mutableStateOf(false) }
    var menu by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var panel by rememberSaveable { mutableStateOf<CodespacePanel?>(null) }
    var filesPath by rememberSaveable { mutableStateOf("") }
    var lastSession by rememberSaveable { mutableStateOf<String?>(null) }
    var shownJob by rememberSaveable { mutableStateOf<Long?>(null) }
    var archiving by remember { mutableStateOf<String?>(null) }
    var renaming by remember { mutableStateOf(false) }
    var resuming by remember { mutableStateOf(false) }
    var stopping by remember { mutableStateOf(false) }
    var renamingCodespace by remember { mutableStateOf(false) }
    var creating by remember { mutableStateOf(false) }
    var changingDirectory by remember { mutableStateOf(false) }
    var closing by remember { mutableStateOf<Pair<OracleLink, Codespace>?>(null) }
    val notesState = rememberNotesState()
    val seen = remember { mutableSetOf<String>() }
    val oracle = app.oracles.get(loom, link.host)
    val codespace = oracle.codespaces.firstOrNull { it.instance == link.instance }
    val sessions = link.sessions.filter { !it.archived }.sortedBy { it.createdAt }
    val terminals = link.terminalNumbers
    val listed: List<CodespaceTab> =
        sessions.map { CodespaceTab.Session(it.id) } + terminals.map { CodespaceTab.Terminal(it) }
    val selected: CodespaceTab? = when {
        notes -> CodespaceTab.Notes
        terminal != null -> CodespaceTab.Terminal(terminal)
        session != null -> CodespaceTab.Session(session)
        else -> listed.firstOrNull()
    }
    val tabs = if (selected is CodespaceTab.Terminal && selected !in listed) listed + selected else listed
    val panelSession = (selected as? CodespaceTab.Session)?.id
        ?: lastSession?.takeIf { id -> sessions.any { it.id == id } }
        ?: sessions.firstOrNull()?.id
    val othersNeedYou = sessions.any {
        CodespaceTab.Session(it.id) != selected &&
            (it.status == SessionStatus.WAITING_APPROVAL || it.status == SessionStatus.COMPLETED)
    }
    val codespaceLabel = codespace?.let(::codespaceTitle) ?: codespaceName(link)

    fun show(tab: CodespaceTab?) {
        val screen = when (tab) {
            is CodespaceTab.Session -> Screen.Codespace(link.host, link.instance, session = tab.id)
            is CodespaceTab.Terminal -> Screen.Codespace(link.host, link.instance, terminal = tab.number)
            CodespaceTab.Notes -> Screen.Codespace(link.host, link.instance, notes = true)
            null -> Screen.Codespace(link.host, link.instance)
        }
        if (app.navigator.current is Screen.Codespace) app.navigator.replace(screen)
    }

    fun newSession() { creating = true }

    fun newSessionIn(directory: String?, name: String? = null, branch: String? = null) = scope.launch {
        try {
            val session = link.awaitConnection().createSession(null, directory, branch, name)
            show(CodespaceTab.Session(session.id))
        } catch (e: kotlinx.coroutines.CancellationException) {
            throw e
        } catch (e: Exception) {
            error = e.userMessage()
        }
    }

    fun archive(id: String) = scope.launch {
        try {
            link.connection().archiveSession(id, true)
            if (selected == CodespaceTab.Session(id)) {
                show(tabs.firstOrNull { it != CodespaceTab.Session(id) })
            }
        } catch (e: kotlinx.coroutines.CancellationException) {
            throw e
        } catch (e: Exception) {
            error = e.userMessage()
        }
    }

    fun requestArchive(id: String) {
        if (link.runningJobs(id) > 0) {
            archiving = id
        } else {
            archive(id)
        }
    }

    val ids = sessions.map { it.id }
    LaunchedEffect(selected, ids) {
        val shown = (selected as? CodespaceTab.Session)?.id
        if (shown != null && shown in seen && shown !in ids) show(tabs.firstOrNull())
        seen.addAll(ids)
        if (shown != null) lastSession = shown
    }
    LaunchedEffect(link) {
        link.notices.collect { snackbar.showSnackbar(it.message) }
    }
    DisposableEffect(link) {
        onDispose {
            if (!app.navigator.follows(link.host, link.instance)) {
                for (open in link.sessions) {
                    app.scope.launch { link.closeSession(open.id) }
                }
            }
        }
    }

    Scaffold(
        topBar = {
            Column {
                LoomTopBar(
                    selected?.let { tabTitle(link, it) } ?: codespaceLabel,
                    subtitle = selected?.let { tabSubtitle(link, it, codespaceLabel) },
                    onBack = { app.navigator.pop() },
                    onTitle = { switching = true },
                    titleLabel = if (othersNeedYou) "Switch session; another session needs you" else "Switch session",
                    titleBadge = othersNeedYou,
                ) {
                    if (selected == CodespaceTab.Notes) NotesActions(link, notesState, snackbar)
                    IconButton(onClick = { menu = true }) { LoomIcon(LoomIcons.More, "More") }
                    DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                        val close = { menu = false }
                        when (selected) {
                            is CodespaceTab.Terminal -> link.terminal(selected.number)?.let { tab ->
                                MenuEntry("Paste", LoomIcons.ClipboardPaste, close) {
                                    val text = clipboard?.primaryClip?.takeIf { it.itemCount > 0 }
                                        ?.getItemAt(0)?.coerceToText(context)?.toString()
                                    if (!text.isNullOrEmpty()) tab.terminal.paste(text)
                                }
                                MenuEntry("Copy the screen", LoomIcons.Copy, close) {
                                    clipboard?.setPrimaryClip(ClipData.newPlainText("Terminal", tab.terminal.text()))
                                }
                                MenuEntry("Close the terminal", LoomIcons.X, close) {
                                    link.closeTerminal(tab)
                                    show(tabs.firstOrNull { it != selected })
                                }
                                HorizontalDivider()
                            }
                            is CodespaceTab.Session, CodespaceTab.Notes, null -> {}
                        }
                        MenuEntry("Notes", LoomIcons.Notes, close) { show(CodespaceTab.Notes) }
                        for (entry in CodespacePanel.entries) {
                            MenuEntry(entry.label, entry.icon, close) { panel = entry }
                        }
                        if (codespace != null) {
                            HorizontalDivider()
                            if (renamable(codespace)) MenuEntry("Rename codespace", LoomIcons.Pencil, close) { renamingCodespace = true }
                            if (codespace.stoppable) MenuEntry("Stop codespace", LoomIcons.Stop, close) { stopping = true }
                            MenuEntry("Close codespace", LoomIcons.Trash, close) { closing = oracle to codespace }
                        }
                    }
                }
                HorizontalDivider()
            }
        },
        snackbarHost = { LoomSnackbarHost(snackbar) },
    ) { padding ->
        Column(Modifier.fillMaxSize().padding(padding).imePadding()) {
            LinkBanner(link.state, onRetry = link::retryNow)
            error?.let { message ->
                Text(
                    message,
                    color = MaterialTheme.colorScheme.error,
                    style = MaterialTheme.typography.bodySmall,
                    modifier = Modifier.padding(horizontal = LoomSpacing.edge, vertical = 4.dp),
                )
            }
            Box(Modifier.weight(1f).fillMaxWidth()) {
                when (selected) {
                    is CodespaceTab.Session -> states.SaveableStateProvider(selected.key) {
                        ConversationScreen(
                            app,
                            link,
                            selected.id,
                            snackbar,
                            onShowJob = { id ->
                                shownJob = id.toLong()
                                panel = CodespacePanel.JOBS
                            },
                            onNewSession = { newSession() },
                            onNewSessionIn = { newSessionIn(it) },
                            onChangeDirectory = { changingDirectory = true },
                            onResume = { resuming = true },
                            onArchive = { requestArchive(selected.id) },
                            onRename = { renaming = true },
                            onSystemPrompt = {
                                app.navigator.push(Screen.SystemPrompt(link.host, link.instance, selected.id))
                            },
                        )
                    }
                    is CodespaceTab.Terminal -> states.SaveableStateProvider(selected.key) {
                        TerminalScreen(
                            app,
                            link,
                            selected.number,
                            snackbar,
                            onShow = { number -> show(CodespaceTab.Terminal(number)) },
                            onClosed = { show(tabs.firstOrNull { it != selected }) },
                        )
                    }
                    CodespaceTab.Notes -> NotesPanel(link, notesState, link.sessionDirectory(panelSession), snackbar)
                    null -> CenteredMessage(
                        if (link.state == LinkState.Connected) {
                            "No open sessions. Tap the title above to start one."
                        } else {
                            "Connecting to the codespace…"
                        },
                    )
                }
            }
        }
    }

    if (switching) {
        SessionSwitcherSheet(
            title = codespaceLabel,
            subtitle = listOfNotNull(link.host, codespace?.host).joinToString(" · "),
            sessions = sessions,
            terminals = tabs.filterIsInstance<CodespaceTab.Terminal>()
                .map { SwitcherTerminal(it.number, tabTitle(link, it)) },
            selectedSession = (selected as? CodespaceTab.Session)?.id,
            selectedTerminal = (selected as? CodespaceTab.Terminal)?.number,
            notesSelected = selected == CodespaceTab.Notes,
            onSession = { show(CodespaceTab.Session(it)) },
            onTerminal = { show(CodespaceTab.Terminal(it)) },
            onNotes = { show(CodespaceTab.Notes) },
            onArchive = { requestArchive(it) },
            onNewSession = { newSession() },
            onNewTerminal = { show(CodespaceTab.Terminal(0)) },
            onResume = { resuming = true },
            onDismiss = { switching = false },
        )
    }
    panel?.let { current ->
        PanelSheet(
            app,
            link,
            current,
            session = panelSession,
            filesPath = filesPath,
            states = panelStates,
            job = shownJob?.toULong(),
            onPanel = { panel = it },
            onFilesPath = { filesPath = it },
            onJob = { shownJob = it?.toLong() },
            onDismiss = { panel = null },
        )
    }
    val shownSession = (selected as? CodespaceTab.Session)?.id
    if (renaming && shownSession != null) {
        TextInputDialog(
            title = "Rename session",
            initial = link.sessions.firstOrNull { it.id == shownSession }?.title.orEmpty(),
            label = "Title (empty for the first message)",
            confirm = "Rename",
            onConfirm = { title ->
                scope.attempt(snackbar) {
                    link.connection().renameSession(shownSession, title.trim().ifEmpty { null })
                }
            },
            onDismiss = { renaming = false },
        )
    }
    if (creating) {
        NewSessionSheet(
            link = link,
            onCreate = { directory, name, branch ->
                newSessionIn(directory.takeIf { it != link.workspace }, name, branch)
            },
            onDismiss = { creating = false },
        )
    }
    if (changingDirectory && shownSession != null) {
        DirectoryPickerSheet(
            link = link,
            title = "Change the working directory",
            description = "The session works in this directory from its next turn.",
            start = link.sessionDirectory(shownSession),
            confirm = "Change",
            onPick = { directory ->
                scope.attempt(snackbar) {
                    link.connection().setSessionDirectory(shownSession, directory)
                }
            },
            onDismiss = { changingDirectory = false },
        )
    }
    archiving?.let { id ->
        ConfirmDialog(
            title = "Archive the session?",
            text = jobsWarning(link.runningJobs(id).toUInt(), JobsStop.ARCHIVE_SESSION).orEmpty(),
            confirm = "Archive",
            onConfirm = { archive(id) },
            onDismiss = { archiving = null },
        )
    }
    if (resuming) {
        ResumeDialog(
            link,
            onResumed = { resumed -> show(CodespaceTab.Session(resumed.id)) },
            onDismiss = { resuming = false },
        )
    }
    if (renamingCodespace && codespace != null) {
        RenameCodespaceDialog(
            codespace,
            onRename = { name ->
                scope.attempt(snackbar) { oracle.connection().renameCodespace(codespace.id, name) }
            },
            onDismiss = { renamingCodespace = false },
        )
    }
    if (stopping && codespace != null) {
        StopCodespaceDialog(
            warning = jobsWarning(link.runningJobs().toUInt(), JobsStop.STOP_CODESPACE),
            onStop = {
                scope.attempt(snackbar) {
                    oracle.connection().stopCodespace(codespace.id)
                    app.navigator.home()
                }
            },
            onDismiss = { stopping = false },
        )
    }
    CodespaceActions(
        app,
        loom,
        scope,
        snackbar,
        closing = closing,
        onClosingDone = { closing = null },
        onClosed = { app.navigator.home() },
    )
}

private fun codespaceName(link: AgentLink): String = link.workspace?.substringAfterLast('/') ?: "Codespace"

private fun tabSubtitle(link: AgentLink, tab: CodespaceTab, codespace: String): String {
    val directory = (tab as? CodespaceTab.Session)?.let { link.sessionDirectory(it.id) }
        ?.takeIf { it != link.workspace }
    val relative = link.workspace?.let { root -> directory?.removePrefix("$root/") } ?: directory
    return listOfNotNull(codespace, relative).joinToString(" · ")
}

private fun tabTitle(link: AgentLink, tab: CodespaceTab): String = when (tab) {
    is CodespaceTab.Session -> link.sessions.firstOrNull { it.id == tab.id }?.title ?: "Session"
    is CodespaceTab.Terminal ->
        link.terminal(tab.number)?.frame?.title?.takeIf { it.isNotBlank() }
            ?: if (tab.number == 0) "Terminal" else "Terminal ${tab.number}"
    CodespaceTab.Notes -> "Notes"
}
