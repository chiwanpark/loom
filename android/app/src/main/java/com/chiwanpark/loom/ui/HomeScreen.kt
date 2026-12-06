package com.chiwanpark.loom.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.material3.Button
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FloatingActionButton
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import com.chiwanpark.loom.LinkState
import com.chiwanpark.loom.LoomApplication
import com.chiwanpark.loom.OracleLink
import com.chiwanpark.loom.Screen
import com.chiwanpark.loom.core.Codespace
import com.chiwanpark.loom.core.Loom
import com.chiwanpark.loom.core.SessionStatus
import com.chiwanpark.loom.core.age
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull

/** The codespaces of the paired oracles, with what their sessions are doing. Pull down to refresh. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun HomeScreen(app: LoomApplication, loom: Loom) {
    val directory = app.directory
    val snackbar = remember { SnackbarHostState() }
    val scope = rememberCoroutineScope()
    var menu by remember { mutableStateOf(false) }
    var refreshing by remember { mutableStateOf(false) }
    var choosingWorkspace by remember { mutableStateOf(false) }
    var closing by remember { mutableStateOf<Pair<OracleLink, Codespace>?>(null) }

    // Looks for codespaces when the screen opens and whenever the app comes back.
    LaunchedEffect(Unit) {
        directory.refresh(loom)
        app.foreground.drop(1).filter { it }.collect { directory.refresh(loom) }
    }

    val links = app.links.all
    links.forEach { link ->
        LaunchedEffect(link) { link.notices.collect { snackbar.showSnackbar(it.message) } }
    }
    val oracles = directory.hosts.map { app.oracles.get(loom, it.name) }
    oracles.forEach { oracle ->
        LaunchedEffect(oracle) { oracle.notices.collect { snackbar.showSnackbar(it) } }
    }
    val hostColors = directory.hosts.associate { oracle ->
        oracle.name to oracle.hostColors.mapValues { hostColor(it.value) }
    }
    val empty = oracles.all { it.lists?.codespaces.isNullOrEmpty() }
    val inbox = inboxEntries(
        oracles.flatMap { oracle -> oracle.lists?.sessions.orEmpty().map { oracle.host to it } },
    )

    fun refresh() {
        refreshing = true
        directory.refresh(loom)
        scope.launch {
            delay(600)
            withTimeoutOrNull(10_000) {
                snapshotFlow { app.oracles.all.any { it.state == LinkState.Connecting } }.first { !it }
            }
            refreshing = false
        }
    }

    Scaffold(
        topBar = {
            LoomTopBar("Loom") {
                IconButton(onClick = { menu = true }) { LoomIcon(LoomIcons.More, "More") }
                DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                    val close = { menu = false }
                    MenuEntry("Oracles", LoomIcons.Server, close) { app.navigator.push(Screen.Hosts) }
                    MenuEntry("Font", LoomIcons.ALargeSmall, close) { app.navigator.push(Screen.Font) }
                    MenuEntry("About", LoomIcons.Info, close) { app.navigator.push(Screen.About) }
                }
            }
        },
        snackbarHost = { LoomSnackbarHost(snackbar) },
        floatingActionButton = {
            if (oracles.isNotEmpty()) {
                FloatingActionButton(onClick = { choosingWorkspace = true }) { LoomIcon(LoomIcons.Plus, "New codespace") }
            }
        },
    ) { padding ->
        PullToRefreshBox(
            isRefreshing = refreshing,
            onRefresh = ::refresh,
            modifier = Modifier.fillMaxSize().padding(padding),
        ) {
            when {
                directory.hosts.isEmpty() -> Message(
                    "Pair with an oracle to see its codespaces here. Make a link " +
                        "on the Devices page of the desktop client (or run `loom-oracle pair` for the first device), then scan the QR code or paste the link.",
                ) {
                    Button(onClick = { app.navigator.push(Screen.Pair()) }) { Text("Pair with an oracle") }
                }
                empty && oracles.any { it.state is LinkState.Down } -> Message(
                    "The client cannot reach the oracles. Open Oracles in the menu to see why.",
                ) {
                    Button(onClick = { app.navigator.push(Screen.Hosts) }) { Text("Oracles") }
                }
                empty -> Message("No codespaces. To start one, tap +.") {
                    Button(onClick = { choosingWorkspace = true }) { Text("New codespace") }
                }
                else -> LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 88.dp)) {
                    for (oracle in oracles) {
                        val state = oracle.state
                        if (state !is LinkState.Down) continue
                        item(key = "down/${oracle.host}") {
                            LinkBanner(state.copy(message = "${oracle.host}: ${state.message}"), onRetry = oracle::retryNow)
                        }
                    }
                    inboxItems(
                        inbox,
                        showOracle = oracles.size > 1,
                        age = { then -> age((System.currentTimeMillis() / 1000).toULong(), then) },
                        onOpen = { entry ->
                            app.navigator.push(Screen.Codespace(entry.host, entry.instance, entry.session.session.id))
                        },
                    )
                    codespaceItems(
                        app,
                        loom,
                        oracles,
                        hostColors,
                        scope,
                        snackbar,
                        onClose = { oracle, codespace -> closing = oracle to codespace },
                    )
                }
            }
        }
    }

    if (choosingWorkspace) {
        NewCodespaceChooser(
            oracles = oracles,
            onWorkspace = { oracle, workspace ->
                choosingWorkspace = false
                app.navigator.push(Screen.NewCodespace(oracle.host, workspace))
            },
            onNewWorkspace = { oracle ->
                choosingWorkspace = false
                app.navigator.push(Screen.NewWorkspace(oracle.host))
            },
            onDismiss = { choosingWorkspace = false },
        )
    }
    CodespaceActions(
        app,
        loom,
        scope,
        snackbar,
        closing = closing,
        onClosingDone = { closing = null },
    )
}

@Composable
private fun Message(text: String, action: @Composable () -> Unit = {}) {
    LazyColumn(Modifier.fillMaxSize()) {
        item {
            Box(Modifier.fillParentMaxSize().padding(32.dp), Alignment.Center) {
                Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(16.dp)) {
                    Text(text, style = MaterialTheme.typography.bodyLarge, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    action()
                }
            }
        }
    }
}

fun statusLabel(status: SessionStatus): String = when (status) {
    SessionStatus.IDLE -> "Idle"
    SessionStatus.THINKING -> "Thinking"
    SessionStatus.RESPONDING -> "Responding"
    SessionStatus.RUNNING_TOOL -> "Running a tool"
    SessionStatus.WAITING_APPROVAL -> "Waiting for approval"
    SessionStatus.WAITING_FOR_JOB -> "Waiting for a job"
    SessionStatus.COMPLETED -> "Completed"
}

/** What a session is doing, as an icon; an idle one has a quiet dot. */
@Composable
fun SessionStatusIcon(status: SessionStatus) {
    val description = statusLabel(status)
    when (status) {
        SessionStatus.IDLE -> LoomIcon(
            LoomIcons.Circle,
            description,
            size = 20.dp,
            tint = MaterialTheme.colorScheme.outlineVariant,
        )
        SessionStatus.THINKING -> LoomIcon(
            LoomIcons.Brain,
            description,
            size = 20.dp,
            tint = MaterialTheme.colorScheme.primary,
        )
        SessionStatus.RESPONDING -> LoomIcon(
            LoomIcons.Pencil,
            description,
            size = 20.dp,
            tint = MaterialTheme.colorScheme.primary,
        )
        SessionStatus.RUNNING_TOOL, SessionStatus.WAITING_FOR_JOB ->
            SpinningIcon(description, size = 20.dp, tint = MaterialTheme.colorScheme.primary)
        SessionStatus.WAITING_APPROVAL -> LoomIcon(
            LoomIcons.TriangleAlert,
            description,
            size = 20.dp,
            tint = LoomColors.warning,
        )
        SessionStatus.COMPLETED -> LoomIcon(
            LoomIcons.CircleCheck,
            description,
            size = 20.dp,
            tint = LoomColors.success,
        )
    }
}
