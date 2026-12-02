package com.chiwanpark.loom.ui

import android.content.ClipData
import android.content.ClipboardManager
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.PrimaryScrollableTabRow
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Tab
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
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.chiwanpark.loom.AgentLink
import com.chiwanpark.loom.LinkState
import com.chiwanpark.loom.LoomApplication
import com.chiwanpark.loom.OracleLink
import com.chiwanpark.loom.Screen
import com.chiwanpark.loom.codespaceTitle
import com.chiwanpark.loom.core.Codespace
import com.chiwanpark.loom.core.CodespaceStatus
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
}

@Composable
fun CodespaceScreen(app: LoomApplication, loom: Loom, link: AgentLink, session: String?, terminal: Int?) {
    val scope = rememberCoroutineScope()
    val snackbar = remember { SnackbarHostState() }
    val context = LocalContext.current
    val clipboard = remember(context) { context.getSystemService(ClipboardManager::class.java) }
    val states = rememberSaveableStateHolder()
    val panelStates = rememberSaveableStateHolder()
    var adding by remember { mutableStateOf(false) }
    var menu by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var panel by rememberSaveable { mutableStateOf<CodespacePanel?>(null) }
    var filesPath by rememberSaveable { mutableStateOf("") }
    var lastSession by rememberSaveable { mutableStateOf<String?>(null) }
    var shownJob by rememberSaveable { mutableStateOf<Long?>(null) }
    var archiving by remember { mutableStateOf<String?>(null) }
    var renaming by remember { mutableStateOf(false) }
    var clearing by remember { mutableStateOf(false) }
    var resuming by remember { mutableStateOf(false) }
    var stopping by remember { mutableStateOf(false) }
    var pullRequest by remember { mutableStateOf<Pair<OracleLink, Codespace>?>(null) }
    var closing by remember { mutableStateOf<Pair<OracleLink, Codespace>?>(null) }
    val seen = remember { mutableSetOf<String>() }
    val oracle = app.oracles.get(loom, link.host)
    val codespace = oracle.codespaces.firstOrNull { it.instance == link.instance }
    val sessions = link.sessions.filter { !it.archived }.sortedBy { it.createdAt }
    val terminals = link.terminalNumbers
    val listed: List<CodespaceTab> =
        sessions.map { CodespaceTab.Session(it.id) } + terminals.map { CodespaceTab.Terminal(it) }
    val selected: CodespaceTab? = when {
        terminal != null -> CodespaceTab.Terminal(terminal)
        session != null -> CodespaceTab.Session(session)
        else -> listed.firstOrNull()
    }
    val tabs = if (selected is CodespaceTab.Terminal && selected !in listed) listed + selected else listed
    val panelSession = (selected as? CodespaceTab.Session)?.id
        ?: lastSession?.takeIf { id -> sessions.any { it.id == id } }
        ?: sessions.firstOrNull()?.id

    fun show(tab: CodespaceTab?) {
        val screen = when (tab) {
            is CodespaceTab.Session -> Screen.Codespace(link.host, link.instance, session = tab.id)
            is CodespaceTab.Terminal -> Screen.Codespace(link.host, link.instance, terminal = tab.number)
            null -> Screen.Codespace(link.host, link.instance)
        }
        if (app.navigator.current is Screen.Codespace) app.navigator.replace(screen)
    }

    fun newSession() = scope.launch {
        try {
            show(CodespaceTab.Session(link.awaitConnection().createSession(null).id))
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
                    codespace?.let(::codespaceTitle) ?: codespaceName(link),
                    subtitle = listOfNotNull(link.host, codespace?.host).joinToString(" · "),
                    onBack = { app.navigator.pop() },
                ) {
                    IconButton(onClick = { menu = true }) { LoomIcon(LoomIcons.More, "More") }
                    DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                        val close = { menu = false }
                        when (selected) {
                            is CodespaceTab.Session -> {
                                val id = selected.id
                                MenuEntry("System prompt", LoomIcons.ScrollText, close) {
                                    app.navigator.push(Screen.SystemPrompt(link.host, link.instance, id))
                                }
                                MenuEntry("Compact the context", LoomIcons.FoldVertical, close) {
                                    scope.attempt(snackbar) { link.connection().compactSession(id) }
                                }
                                MenuEntry("Clear the conversation", LoomIcons.Eraser, close) { clearing = true }
                                MenuEntry("Rename the session", LoomIcons.Pencil, close) { renaming = true }
                                MenuEntry("Archive the session", LoomIcons.Archive, close) { requestArchive(id) }
                                HorizontalDivider()
                            }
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
                            null -> {}
                        }
                        for (entry in CodespacePanel.entries) {
                            MenuEntry(entry.label, entry.icon, close) { panel = entry }
                        }
                        if (codespace != null) {
                            HorizontalDivider()
                            if (codespace.status == CodespaceStatus.READY && codespace.step == null) {
                                MenuEntry("Open pull request", LoomIcons.GitPullRequest, close) {
                                    pullRequest = oracle to codespace
                                }
                            }
                            if (codespace.stoppable) MenuEntry("Stop codespace", LoomIcons.Stop, close) { stopping = true }
                            MenuEntry("Close codespace", LoomIcons.Trash, close) { closing = oracle to codespace }
                        }
                    }
                }
                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                    Box(Modifier.weight(1f)) {
                        if (tabs.isNotEmpty()) {
                            PrimaryScrollableTabRow(
                                selectedTabIndex = tabs.indexOf(selected).coerceAtLeast(0),
                                edgePadding = 0.dp,
                                divider = {},
                            ) {
                                for (tab in tabs) {
                                    Tab(
                                        selected = tab == selected,
                                        onClick = { show(tab) },
                                        text = {
                                            TabLabel(link, tab, onClose = {
                                                if (tab is CodespaceTab.Session) requestArchive(tab.id)
                                            })
                                        },
                                    )
                                }
                            }
                        }
                    }
                    Box {
                        IconButton(onClick = { adding = true }) { LoomIcon(LoomIcons.Plus, "New tab") }
                        DropdownMenu(expanded = adding, onDismissRequest = { adding = false }) {
                            val close = { adding = false }
                            MenuEntry("New session", LoomIcons.MessageSquareCode, close) { newSession() }
                            MenuEntry("New terminal", LoomIcons.Terminal, close) { show(CodespaceTab.Terminal(0)) }
                            MenuEntry("Resume a session", LoomIcons.ArchiveRestore, close) { resuming = true }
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
                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 4.dp),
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
                    null -> CenteredMessage(
                        if (link.state == LinkState.Connected) {
                            "No open sessions. Start one with + above."
                        } else {
                            "Connecting to the codespace…"
                        },
                    )
                }
            }
        }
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
    archiving?.let { id ->
        ConfirmDialog(
            title = "Archive the session?",
            text = jobsWarning(link.runningJobs(id).toUInt(), JobsStop.ARCHIVE_SESSION).orEmpty(),
            confirm = "Archive",
            onConfirm = { archive(id) },
            onDismiss = { archiving = null },
        )
    }
    if (clearing && shownSession != null) {
        val warning = jobsWarning(link.runningJobs(shownSession).toUInt(), JobsStop.CLEAR_SESSION)
        ConfirmDialog(
            title = "Clear the conversation?",
            text = listOfNotNull(
                warning,
                "The agent forgets the conversation. The session's tasks and the agent's notes stay.",
            ).joinToString(" "),
            confirm = "Clear",
            onConfirm = { scope.attempt(snackbar) { link.connection().clearSession(shownSession) } },
            onDismiss = { clearing = false },
        )
    }
    if (resuming) {
        ResumeDialog(
            link,
            onResumed = { resumed -> show(CodespaceTab.Session(resumed.id)) },
            onDismiss = { resuming = false },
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
        pullRequest = pullRequest,
        onPullRequestDone = { pullRequest = null },
        closing = closing,
        onClosingDone = { closing = null },
        onClosed = { app.navigator.home() },
    )
}

private fun codespaceName(link: AgentLink): String = link.workspace?.substringAfterLast('/') ?: "Codespace"

@Composable
private fun TabLabel(link: AgentLink, tab: CodespaceTab, onClose: () -> Unit) {
    Row(verticalAlignment = Alignment.CenterVertically) {
        when (tab) {
            is CodespaceTab.Session -> {
                val summary = link.sessions.firstOrNull { it.id == tab.id }
                if (summary != null && summary.status != SessionStatus.IDLE) {
                    SessionStatusIcon(summary.status)
                } else {
                    LoomIcon(LoomIcons.MessageSquareCode, null, size = 18.dp)
                }
                Text(
                    summary?.title ?: "Session",
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.widthIn(max = 160.dp).padding(start = 6.dp),
                )
                IconButton(onClick = onClose, modifier = Modifier.size(28.dp)) {
                    LoomIcon(LoomIcons.X, "Archive the session", size = 16.dp)
                }
            }
            is CodespaceTab.Terminal -> {
                LoomIcon(LoomIcons.Terminal, null, size = 18.dp)
                val title = link.terminal(tab.number)?.frame?.title?.takeIf { it.isNotBlank() }
                Text(
                    title ?: if (tab.number == 0) "Terminal" else "Terminal ${tab.number}",
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.widthIn(max = 160.dp).padding(start = 6.dp),
                )
            }
        }
    }
}
