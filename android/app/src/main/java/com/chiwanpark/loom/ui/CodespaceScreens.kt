package com.chiwanpark.loom.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.chiwanpark.loom.LinkState
import com.chiwanpark.loom.LoomApplication
import com.chiwanpark.loom.OracleLink
import com.chiwanpark.loom.Screen
import com.chiwanpark.loom.codespaceTitle
import com.chiwanpark.loom.core.AgentConnection
import com.chiwanpark.loom.core.Codespace
import com.chiwanpark.loom.core.CodespaceActivity
import com.chiwanpark.loom.core.CodespaceStatus
import com.chiwanpark.loom.core.JobsStop
import com.chiwanpark.loom.core.Loom
import com.chiwanpark.loom.core.LoomException
import com.chiwanpark.loom.core.NewCodespaceForm
import com.chiwanpark.loom.core.NewCodespaceRequest
import com.chiwanpark.loom.core.OracleModels
import com.chiwanpark.loom.core.RepositoryChoice
import com.chiwanpark.loom.core.RepositoryState
import com.chiwanpark.loom.core.closePlan
import com.chiwanpark.loom.core.inTime
import com.chiwanpark.loom.core.jobsWarning
import com.chiwanpark.loom.userMessage
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch

private fun starting(status: CodespaceStatus) =
    status == CodespaceStatus.PROVISIONING || status == CodespaceStatus.STARTING

private fun stopped(codespace: Codespace) = codespace.status == CodespaceStatus.STOPPED

private fun resume(app: LoomApplication, oracle: OracleLink, codespace: Codespace, scope: CoroutineScope, snackbar: SnackbarHostState) =
    scope.attempt(snackbar) {
        oracle.connection().resumeCodespace(codespace.id)
        app.navigator.push(Screen.CodespaceProgress(oracle.host, codespace.id))
    }

private suspend fun codespaceConnection(app: LoomApplication, loom: Loom, oracle: OracleLink, codespace: Codespace): AgentConnection {
    val instance = codespace.instance?.takeIf { codespace.status == CodespaceStatus.READY }
        ?: throw LoomException.Offline("The codespace is ${codespace.state}. Its agent is not ready.")
    return app.links.get(loom, oracle.host, instance).awaitConnection()
}

fun openCodespace(
    app: LoomApplication,
    loom: Loom,
    oracle: OracleLink,
    codespace: Codespace,
    scope: CoroutineScope,
    snackbar: SnackbarHostState,
    fresh: Boolean = false,
    replace: Boolean = false,
) = scope.attempt(snackbar) {
    val instance = codespace.instance ?: throw LoomException.Offline("The codespace has no agent yet.")
    val open = oracle.lists?.sessions.orEmpty()
        .any { it.codespace == codespace.id && !it.session.archived }
    val session = if (fresh) {
        codespaceConnection(app, loom, oracle, codespace).createSession(null).id
    } else if (open) {
        null
    } else {
        val agent = codespaceConnection(app, loom, oracle, codespace)
        if (agent.listSessions().none { !it.archived }) agent.createSession(null).id else null
    }
    val screen = Screen.Codespace(oracle.host, instance, session)
    if (replace) {
        app.navigator.replace(screen)
    } else {
        app.navigator.push(screen)
    }
}

@Composable
fun NewCodespaceChooser(
    oracles: List<OracleLink>,
    onWorkspace: (OracleLink, String) -> Unit,
    onNewWorkspace: (OracleLink) -> Unit,
    onDismiss: () -> Unit,
) {
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("New codespace") },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState())) {
                for (oracle in oracles) {
                    for (workspace in oracle.lists?.workspaces.orEmpty()) {
                        CompactListItem(
                            modifier = Modifier.clickable { onWorkspace(oracle, workspace.name) },
                            leadingContent = { LoomIcon(LoomIcons.FolderGit, null, size = 20.dp) },
                            headlineContent = { Text(workspace.name) },
                            supportingContent = {
                                Text(
                                    "${oracle.host} · " + workspace.repositories.joinToString(", ") { it.directory },
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            },
                        )
                    }
                }
                for (oracle in oracles) {
                    CompactListItem(
                        modifier = Modifier.clickable { onNewWorkspace(oracle) },
                        leadingContent = { LoomIcon(LoomIcons.FolderPlus, null, size = 20.dp) },
                        headlineContent = { Text(if (oracles.size > 1) "New workspace on ${oracle.host}" else "New workspace") },
                    )
                }
            }
        },
        confirmButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}

fun LazyListScope.codespaceItems(
    app: LoomApplication,
    loom: Loom,
    oracles: List<OracleLink>,
    hostColors: Map<String, Map<String, Color?>>,
    scope: CoroutineScope,
    snackbar: SnackbarHostState,
    onClose: (OracleLink, Codespace) -> Unit,
) {
    val manyOracles = oracles.size > 1
    val all = oracles.flatMap { oracle -> oracle.lists?.codespaces.orEmpty().map { oracle to it } }

    fun LazyListScope.row(key: String, oracle: OracleLink, codespace: Codespace, title: String) {
        item(key = key) {
            CodespaceRow(
                codespace,
                title = title,
                hostColor = hostColors[oracle.host]?.get(codespace.host),
                runningJobs = app.links.all
                    .firstOrNull { it.host == oracle.host && it.instance == codespace.instance }
                    ?.runningJobs() ?: 0,
                onOpen = {
                    when {
                        codespace.status == CodespaceStatus.READY && codespace.step == null ->
                            openCodespace(app, loom, oracle, codespace, scope, snackbar)
                        stopped(codespace) -> resume(app, oracle, codespace, scope, snackbar)
                        else -> app.navigator.push(Screen.CodespaceProgress(oracle.host, codespace.id))
                    }
                },
                onNewSession = { openCodespace(app, loom, oracle, codespace, scope, snackbar, fresh = true) },
                onProgress = { app.navigator.push(Screen.CodespaceProgress(oracle.host, codespace.id)) },
                onStop = { scope.attempt(snackbar) { oracle.connection().stopCodespace(codespace.id) } },
                onResume = { resume(app, oracle, codespace, scope, snackbar) },
                onClose = { onClose(oracle, codespace) },
            )
            HorizontalDivider()
        }
    }

    for ((group, entries) in all.groupBy { (oracle, codespace) -> oracle.host to codespace.workspace }) {
        val (host, workspace) = group
        item(key = "group/$host/$workspace") {
            GroupHeader(if (manyOracles) "$workspace · $host" else workspace)
        }
        for ((oracle, codespace) in entries) {
            row("codespace/${oracle.host}/${codespace.id}", oracle, codespace, codespace.branch)
        }
    }
}

@Composable
internal fun GroupHeader(text: String) {
    Row(
        Modifier.fillMaxWidth().padding(start = LoomSpacing.edge, end = LoomSpacing.edge, top = 14.dp, bottom = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Text(
            text,
            style = MaterialTheme.typography.titleSmall,
            color = MaterialTheme.colorScheme.primary,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
internal fun CodespaceRow(
    codespace: Codespace,
    title: String,
    hostColor: Color?,
    runningJobs: Int,
    onOpen: () -> Unit,
    onNewSession: () -> Unit,
    onProgress: () -> Unit,
    onStop: () -> Unit,
    onResume: () -> Unit,
    onClose: () -> Unit,
) {
    var menu by remember { mutableStateOf(false) }
    var confirmStop by remember { mutableStateOf(false) }
    val ready = codespace.status == CodespaceStatus.READY
    CompactListItem(
        modifier = Modifier.clickable(onClick = onOpen),
        leadingContent = {
            val activity = codespace.activity
            when {
                activity == CodespaceActivity.NEEDS_APPROVAL ->
                    LoomIcon(LoomIcons.TriangleAlert, "needs approval", size = 20.dp, tint = LoomColors.warning)
                activity == CodespaceActivity.WORKING ->
                    SpinningIcon("working", size = 20.dp, tint = MaterialTheme.colorScheme.primary)
                activity == CodespaceActivity.COMPLETED ->
                    LoomIcon(LoomIcons.CircleCheck, "completed", size = 20.dp, tint = LoomColors.success)
                starting(codespace.status) || codespace.step != null ->
                    SpinningIcon(codespace.state, size = 20.dp, tint = MaterialTheme.colorScheme.primary)
                codespace.status == CodespaceStatus.FAILED ->
                    LoomIcon(LoomIcons.CircleX, codespace.state, size = 20.dp, tint = MaterialTheme.colorScheme.error)
                stopped(codespace) -> LoomIcon(LoomIcons.Stop, codespace.state, size = 20.dp, tint = LoomColors.warning)
                ready -> LoomIcon(LoomIcons.Container, codespace.state, size = 20.dp, tint = LoomColors.success)
                else -> LoomIcon(LoomIcons.Container, codespace.state, size = 20.dp, tint = MaterialTheme.colorScheme.outline)
            }
        },
        headlineContent = { Text(title, maxLines = 1, overflow = TextOverflow.Ellipsis) },
        supportingContent = {
            val now = System.currentTimeMillis() / 1000
            val deletion = codespace.deleteAt?.let { " · deleted ${inTime(now.toULong(), it)}" }.orEmpty()
            val text = buildAnnotatedString {
                val start = length
                append(codespace.host)
                if (hostColor != null) addStyle(SpanStyle(color = hostColor), start, length)
                append(" · ${codespace.detail}")
                if (stopped(codespace)) append(deletion)
            }
            Text(
                text,
                color = if (codespace.status == CodespaceStatus.FAILED) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
        },
        trailingContent = {
            Box {
                IconButton(onClick = { menu = true }) { LoomIcon(LoomIcons.More, "More") }
                DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                    val close = { menu = false }
                    if (ready && codespace.step == null) MenuEntry("New session", LoomIcons.Plus, close, onNewSession)
                    if (!ready && !stopped(codespace)) MenuEntry("Start progress", LoomIcons.ScrollText, close, onProgress)
                    if (codespace.stoppable) MenuEntry("Stop codespace", LoomIcons.Stop, close) { confirmStop = true }
                    if (stopped(codespace)) MenuEntry("Resume codespace", LoomIcons.Refresh, close, onResume)
                    MenuEntry("Close codespace", LoomIcons.Trash, close, onClose)
                }
            }
        },
    )
    if (confirmStop) {
        StopCodespaceDialog(
            warning = jobsWarning(runningJobs.toUInt(), JobsStop.STOP_CODESPACE),
            onStop = onStop,
            onDismiss = { confirmStop = false },
        )
    }
}

@Composable
fun StopCodespaceDialog(warning: String? = null, onStop: () -> Unit, onDismiss: () -> Unit) {
    ConfirmDialog(
        title = "Stop codespace?",
        text = listOfNotNull(
            "Its sessions and terminals end. The files stay, and you can resume the codespace later.",
            warning,
        ).joinToString(" "),
        confirm = "Stop",
        onConfirm = onStop,
        onDismiss = onDismiss,
    )
}

@Composable
fun CodespaceActions(
    app: LoomApplication,
    loom: Loom,
    scope: CoroutineScope,
    snackbar: SnackbarHostState,
    closing: Pair<OracleLink, Codespace>?,
    onClosingDone: () -> Unit,
    onClosed: () -> Unit = {},
) {
    val (closeOracle, closeCodespace) = closing ?: (null to null)
    if (closeOracle != null && closeCodespace != null && closeCodespace.status != CodespaceStatus.READY) {
        val oracle = closeOracle
        val codespace = closeCodespace
            ConfirmDialog(
                title = "Close codespace?",
                text = "The codespace ${codespaceTitle(codespace)} is ${codespace.state}, so the app cannot ask its agent " +
                    "for unsaved work. The oracle removes the container and its data.",
                confirm = "Close",
                onConfirm = {
                    scope.attempt(snackbar) {
                        oracle.connection().closeCodespace(codespace.id)
                        onClosed()
                    }
                },
                onDismiss = onClosingDone,
            )
    } else if (closeOracle != null && closeCodespace != null) {
        val oracle = closeOracle
        val codespace = closeCodespace
        var repositories by remember(codespace.id) { mutableStateOf<List<RepositoryState>?>(null) }
        var jobsNote by remember(codespace.id) { mutableStateOf<String?>(null) }
        var connection by remember(codespace.id) { mutableStateOf<AgentConnection?>(null) }
        LaunchedEffect(codespace.id) {
            try {
                val conn = codespaceConnection(app, loom, oracle, codespace)
                connection = conn
                repositories = conn.repositories()
                val running = runCatching { conn.listJobs().count { it.running } }.getOrDefault(0)
                jobsNote = jobsWarning(running.toUInt(), JobsStop.CLOSE_CODESPACE)
            } catch (e: LoomException) {
                snackbar.showSnackbar("The app cannot read the repositories of the codespace: ${e.userMessage()}")
                onClosingDone()
            }
        }
        CloseCodespaceDialog(
            title = codespaceTitle(codespace),
            repositories = repositories,
            jobsNote = jobsNote,
            onClose = { push, message ->
                val conn = connection ?: return@CloseCodespaceDialog
                onClosingDone()
                scope.attempt(snackbar) {
                    if (push.isNotEmpty()) {
                        val after = conn.pushRepositories(push, message)
                        val failed = after.filter { it.directory in push && (it.error != null || it.needsChoice) }
                        if (failed.isNotEmpty()) {
                            snackbar.showSnackbar(
                                "The push failed, so the codespace stays open. " +
                                    failed.joinToString("; ") { "${it.directory}: ${it.detail}" },
                            )
                            return@attempt
                        }
                    }
                    oracle.connection().closeCodespace(codespace.id)
                    onClosed()
                }
            },
            onDismiss = onClosingDone,
        )
    }
}

private enum class Choice { Push, Discard }

@Composable
private fun CloseCodespaceDialog(
    title: String,
    repositories: List<RepositoryState>?,
    jobsNote: String?,
    onClose: (List<String>, String?) -> Unit,
    onDismiss: () -> Unit,
) {
    val choices = remember { mutableStateMapOf<String, Choice>() }
    var message by remember { mutableStateOf("") }
    var error by remember { mutableStateOf<String?>(null) }
    val withWork = repositories.orEmpty().filter { it.needsChoice }
    val needsMessage = withWork.any { it.changedFiles > 0u && choices[it.directory] == Choice.Push }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Close codespace") },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(
                    if (repositories != null && withWork.isEmpty()) {
                        "Close the codespace $title. No repository has unsaved work. The oracle removes the container and its data."
                    } else {
                        "Close the codespace $title. The oracle removes the container and its data. " +
                            "For each repository with unsaved work, push the branch or discard the work."
                    },
                )
                jobsNote?.let { Text(it, color = LoomColors.warning) }
                if (repositories == null) LinearProgressIndicator(Modifier.fillMaxWidth())
                for (repository in withWork) {
                    Column {
                        Text(repository.directory, style = MaterialTheme.typography.bodyLarge)
                        Text(
                            "${repository.branch} · ${repository.detail}",
                            style = MaterialTheme.typography.bodySmall,
                            color = if (repository.error != null) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            FilterChip(
                                selected = choices[repository.directory] == Choice.Push,
                                enabled = repository.error == null,
                                onClick = { choices[repository.directory] = Choice.Push },
                                label = { Text("Push") },
                            )
                            FilterChip(
                                selected = choices[repository.directory] == Choice.Discard,
                                onClick = { choices[repository.directory] = Choice.Discard },
                                label = { Text("Discard") },
                            )
                        }
                    }
                }
                if (needsMessage) {
                    OutlinedTextField(
                        value = message,
                        onValueChange = { message = it },
                        label = { Text("Commit message") },
                        singleLine = true,
                    )
                }
                error?.let { Text(it, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodySmall) }
            }
        },
        confirmButton = {
            TextButton(
                enabled = repositories != null,
                onClick = {
                    val push = choices.filterValues { it == Choice.Push }.keys.toList()
                    val discard = choices.filterValues { it == Choice.Discard }.keys.toList()
                    val text = message.trim().ifEmpty { null }
                    try {
                        val planned = closePlan(repositories.orEmpty(), push, discard, text)
                        onClose(planned, text)
                    } catch (e: LoomException) {
                        error = e.userMessage()
                    }
                },
            ) { Text("Close codespace", color = MaterialTheme.colorScheme.error) }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}

class RepositoryDraft(val directory: String, val baseBranchHint: String) {
    var enabled by mutableStateOf(true)
    var baseBranch by mutableStateOf("")
    var branch by mutableStateOf("")
}

class NewCodespaceDraft(form: NewCodespaceForm) {
    var preset by mutableStateOf(form.preset)
    var cpus by mutableStateOf(form.cpus.toString())
    var memory by mutableStateOf(form.memory)
    val repositories = form.repositories.map { RepositoryDraft(it.directory, it.baseBranch ?: "the default branch") }
    var message by mutableStateOf("")
    var model by mutableStateOf<String?>(null)
}

@Composable
fun NewCodespaceScreen(app: LoomApplication, oracle: OracleLink, workspace: String) {
    val snackbar = remember { SnackbarHostState() }
    val scope = rememberCoroutineScope()
    var form by remember { mutableStateOf<NewCodespaceForm?>(null) }
    var draft by remember { mutableStateOf<NewCodespaceDraft?>(null) }
    var models by remember { mutableStateOf<OracleModels?>(null) }
    var creating by remember { mutableStateOf(false) }
    val connected = oracle.state == LinkState.Connected

    LaunchedEffect(connected) {
        if (!connected || form != null) return@LaunchedEffect
        try {
            val loaded = oracle.connection().newCodespaceForm(workspace)
            draft = NewCodespaceDraft(loaded)
            form = loaded
        } catch (e: LoomException) {
            snackbar.showSnackbar(e.userMessage())
        }
    }
    val preset = draft?.preset
    LaunchedEffect(draft, preset) {
        val current = draft ?: return@LaunchedEffect
        models = null
        current.model = null
        val chosen = preset ?: return@LaunchedEffect
        try {
            val loaded = oracle.connection().models(chosen)
            models = loaded
            current.model = loaded.defaultModel
        } catch (e: LoomException) {
            snackbar.showSnackbar(e.userMessage())
        }
    }

    fun create() {
        val loaded = form ?: return
        val current = draft ?: return
        val chosen = current.preset ?: run {
            scope.launch { snackbar.showSnackbar("Select a preset.") }
            return
        }
        val count = current.cpus.trim().toUIntOrNull()
        if (count == null || count == 0u) {
            scope.launch { snackbar.showSnackbar("“${current.cpus}” is not a number of CPUs.") }
            return
        }
        if (current.repositories.none { it.enabled }) {
            scope.launch { snackbar.showSnackbar("Select one repository or more to clone.") }
            return
        }
        creating = true
        scope.launch {
            try {
                val created = oracle.connection().createCodespace(
                    NewCodespaceRequest(
                        workspace = loaded.workspace,
                        preset = chosen,
                        cpus = count,
                        memory = current.memory,
                        repositories = current.repositories.map {
                            RepositoryChoice(it.directory, it.enabled, it.baseBranch, it.branch)
                        },
                        firstMessage = current.message.trim().ifEmpty { null },
                        model = current.model,
                    ),
                )
                app.navigator.replace(Screen.CodespaceProgress(oracle.host, created.codespace.id, created.warnings))
            } catch (e: LoomException) {
                snackbar.showSnackbar(e.userMessage())
            } finally {
                creating = false
            }
        }
    }

    Scaffold(
        topBar = { LoomTopBar("New codespace", subtitle = "$workspace on ${oracle.host}", onBack = { app.navigator.pop() }) },
        snackbarHost = { LoomSnackbarHost(snackbar) },
    ) { padding ->
        val loaded = form
        val current = draft
        if (loaded == null || current == null) {
            Box(Modifier.fillMaxSize().padding(padding), Alignment.Center) {
                if (oracle.state is LinkState.Down) {
                    Text((oracle.state as LinkState.Down).message, color = MaterialTheme.colorScheme.error)
                } else {
                    CircularProgressIndicator()
                }
            }
            return@Scaffold
        }
        NewCodespaceFields(
            form = loaded,
            draft = current,
            models = models,
            creating = creating,
            connected = connected,
            onCreate = ::create,
            modifier = Modifier.fillMaxSize().padding(padding).imePadding(),
        )
    }
}

@Composable
fun NewCodespaceFields(
    form: NewCodespaceForm,
    draft: NewCodespaceDraft,
    models: OracleModels?,
    creating: Boolean,
    connected: Boolean,
    onCreate: () -> Unit,
    modifier: Modifier = Modifier,
) {
    var presetMenu by remember { mutableStateOf(false) }
    var modelMenu by remember { mutableStateOf(false) }
    val preset = draft.preset
    val model = draft.model
    Column(
        modifier.verticalScroll(rememberScrollState()).padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Text(
            "The codespace runs on the host ${form.host}" + (form.hostDetail?.let { " ($it)" } ?: "") + ".",
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Text("Preset", style = MaterialTheme.typography.titleSmall)
        Box {
            OutlinedButton(onClick = { presetMenu = true }) { Text(preset ?: "Select a preset") }
            DropdownMenu(expanded = presetMenu, onDismissRequest = { presetMenu = false }) {
                for (choice in form.presets) {
                    MenuEntry(choice.name, if (choice.name == preset) LoomIcons.Check else LoomIcons.Circle, { presetMenu = false }) {
                        draft.preset = choice.name
                    }
                }
            }
        }
        if (form.presets.isEmpty()) {
            Text(
                "The oracle has no presets. Make a preset in the oracle settings of the desktop client first.",
                style = MaterialTheme.typography.bodySmall,
                color = LoomColors.warning,
            )
        }
        form.presets.firstOrNull { it.name == preset }?.let { chosen ->
            Text(
                if (chosen.modelAccounts.isEmpty()) {
                    "The preset names no model accounts."
                } else {
                    "Model accounts: ${chosen.modelAccounts.joinToString(", ")}."
                },
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            OutlinedTextField(
                value = draft.cpus,
                onValueChange = { draft.cpus = it },
                label = { Text("CPUs") },
                singleLine = true,
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                modifier = Modifier.weight(1f),
            )
            OutlinedTextField(
                value = draft.memory,
                onValueChange = { draft.memory = it },
                label = { Text("Memory") },
                singleLine = true,
                modifier = Modifier.weight(1f),
            )
        }
        RepositoryChoices(draft.repositories)
        HorizontalDivider()
        OutlinedTextField(
            value = draft.message,
            onValueChange = { draft.message = it },
            label = { Text("First message (optional)") },
            minLines = 3,
            modifier = Modifier.fillMaxWidth(),
        )
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Text("Model", style = MaterialTheme.typography.bodyMedium)
            Box {
                val label = models?.models?.firstOrNull { it.id == model }?.label ?: model ?: "Default model of the agent"
                OutlinedButton(onClick = { modelMenu = true }) {
                    Text(label, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
                DropdownMenu(expanded = modelMenu, onDismissRequest = { modelMenu = false }) {
                    for (choice in models?.models.orEmpty()) {
                        MenuEntry(choice.label, if (choice.id == model) LoomIcons.Check else LoomIcons.Circle, { modelMenu = false }) {
                            draft.model = choice.id
                        }
                    }
                    MenuEntry(
                        "Default model of the agent",
                        if (model == null) LoomIcons.Check else LoomIcons.Circle,
                        { modelMenu = false },
                    ) { draft.model = null }
                }
            }
        }
        for (error in models?.errors.orEmpty()) {
            Text("Models: $error", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
            Button(enabled = !creating && connected && preset != null, onClick = onCreate) {
                if (creating) {
                    CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp)
                    Box(Modifier.width(8.dp))
                }
                Text("Create")
            }
        }
    }
}

@Composable
private fun RepositoryChoices(repositories: List<RepositoryDraft>) {
    val branchKeyboard = KeyboardOptions(
        capitalization = KeyboardCapitalization.None,
        autoCorrectEnabled = false,
        keyboardType = KeyboardType.Ascii,
    )
    val branchStyle = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace)

    @Composable
    fun BranchField(label: String, value: String, hint: String, onChange: (String) -> Unit, modifier: Modifier) {
        Column(modifier, verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Text(label, style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
            OutlinedTextField(
                value = value,
                onValueChange = onChange,
                placeholder = { Text(hint, style = branchStyle, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                singleLine = true,
                textStyle = branchStyle,
                keyboardOptions = branchKeyboard,
                modifier = Modifier.fillMaxWidth(),
            )
        }
    }

    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text("Repositories", style = MaterialTheme.typography.titleSmall)
        for (repository in repositories) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Checkbox(checked = repository.enabled, onCheckedChange = { repository.enabled = it })
                Text(repository.directory, style = MaterialTheme.typography.bodyLarge)
            }
            if (repository.enabled) {
                Row(Modifier.padding(start = 12.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    BranchField(
                        "Base branch",
                        repository.baseBranch,
                        repository.baseBranchHint,
                        { repository.baseBranch = it },
                        Modifier.weight(1f),
                    )
                    BranchField("Branch", repository.branch, "loom/<ID>", { repository.branch = it }, Modifier.weight(1f))
                }
            }
        }
        Text(
            "The codespace clones the selected repositories and makes the branch from the base branch in each one. " +
                "An empty branch is loom/<codespace ID>.",
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

@Composable
fun CodespaceProgressScreen(
    app: LoomApplication,
    loom: Loom,
    oracle: OracleLink,
    id: String,
    warnings: List<String> = emptyList(),
) {
    val snackbar = remember { SnackbarHostState() }
    val scope = rememberCoroutineScope()
    val codespace = oracle.codespace(id)
    val steps = remember(oracle.lists) { runCatching { oracle.connection().progress(id) }.getOrDefault(emptyList()) }
    Scaffold(
        topBar = {
            LoomTopBar(
                "Codespace start",
                subtitle = codespace?.let(::codespaceTitle),
                onBack = { app.navigator.pop() },
            )
        },
        snackbarHost = { LoomSnackbarHost(snackbar) },
    ) { padding ->
        Column(
            Modifier.fillMaxSize().padding(padding).verticalScroll(rememberScrollState()).padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            if (codespace == null) {
                Text("The oracle does not list this codespace.", color = MaterialTheme.colorScheme.onSurfaceVariant)
                return@Column
            }
            val color = when (codespace.status) {
                CodespaceStatus.READY -> LoomColors.success
                CodespaceStatus.FAILED -> MaterialTheme.colorScheme.error
                CodespaceStatus.STOPPED -> LoomColors.warning
                else -> MaterialTheme.colorScheme.primary
            }
            if (starting(codespace.status)) LinearProgressIndicator(Modifier.fillMaxWidth())
            Text(codespace.state, color = color, style = MaterialTheme.typography.titleMedium)
            Text(
                "${codespace.preset ?: "No preset"} · ${codespace.cpus} CPUs · ${codespace.memory}",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            for (warning in warnings) {
                Text("Warning: $warning.", style = MaterialTheme.typography.bodySmall, color = LoomColors.warning)
            }
            HorizontalDivider()
            if (steps.isEmpty()) {
                Text(
                    "No steps yet. The oracle sends them while the codespace starts.",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            for (step in steps) {
                Text(step, style = MaterialTheme.typography.bodySmall, fontFamily = FontFamily.Monospace)
            }
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
                Button(
                    enabled = codespace.status == CodespaceStatus.READY,
                    onClick = { openCodespace(app, loom, oracle, codespace, scope, snackbar, replace = true) },
                ) { Text("Open") }
            }
        }
    }
    LaunchedEffect(Unit) { oracle.notices.collect { scope.launch { snackbar.showSnackbar(it) } } }
}
