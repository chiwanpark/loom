package com.chiwanpark.loom.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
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
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.chiwanpark.loom.LinkState
import com.chiwanpark.loom.LoomApplication
import com.chiwanpark.loom.OracleLink
import com.chiwanpark.loom.Screen
import com.chiwanpark.loom.core.LoomException
import com.chiwanpark.loom.core.NewWorkspaceForm
import com.chiwanpark.loom.core.NewWorkspaceRequest
import com.chiwanpark.loom.core.RepositorySearchResult
import com.chiwanpark.loom.core.WorkspaceMount
import com.chiwanpark.loom.core.WorkspaceRepository
import com.chiwanpark.loom.core.repositoryDirectory
import com.chiwanpark.loom.core.repositoryUrl
import com.chiwanpark.loom.userMessage
import kotlinx.coroutines.launch

private val codeKeyboard = KeyboardOptions(
    capitalization = KeyboardCapitalization.None,
    autoCorrectEnabled = false,
    keyboardType = KeyboardType.Ascii,
)

private fun repositoryDetail(repository: WorkspaceRepository): String = buildList {
    add(repository.url)
    repository.baseBranch?.let { add("base $it") }
    repository.provider?.let { add(it) }
}.joinToString(" · ")

@Composable
fun NewWorkspaceScreen(app: LoomApplication, oracle: OracleLink) {
    val snackbar = remember { SnackbarHostState() }
    val scope = rememberCoroutineScope()
    var form by remember { mutableStateOf<NewWorkspaceForm?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var name by remember { mutableStateOf("") }
    var host by remember { mutableStateOf<String?>(null) }
    val repositories = remember { mutableStateListOf<WorkspaceRepository>() }
    val volumes = remember { mutableStateListOf<WorkspaceMount>() }
    val credentials = remember { mutableStateListOf<String>() }
    var secrets by remember { mutableStateOf("") }
    var secretFiles by remember { mutableStateOf("") }
    var searching by remember { mutableStateOf(false) }
    var editing by remember { mutableStateOf<Int?>(null) }
    var addingVolume by remember { mutableStateOf(false) }
    var hostMenu by remember { mutableStateOf(false) }
    var environment by remember { mutableStateOf<String?>(null) }
    var environmentMenu by remember { mutableStateOf(false) }
    var preset by remember { mutableStateOf<String?>(null) }
    var presetMenu by remember { mutableStateOf(false) }
    var cpus by remember { mutableStateOf("") }
    var memory by remember { mutableStateOf("") }
    var creating by remember { mutableStateOf(false) }
    val connected = oracle.state == LinkState.Connected

    LaunchedEffect(connected) {
        if (!connected || form != null) return@LaunchedEffect
        try {
            val loaded = oracle.connection().newWorkspaceForm()
            form = loaded
            host = loaded.host
            error = null
            if (repositories.isEmpty()) searching = true
        } catch (e: LoomException) {
            error = e.userMessage()
        }
    }

    fun add(repository: WorkspaceRepository) {
        searching = false
        if (repositories.any { it.url == repository.url }) return
        repositories.add(repository)
        if (name.isBlank()) {
            name = runCatching { oracle.connection().suggestWorkspaceName(repository.url) }.getOrDefault("")
        }
    }

    fun create() {
        val chosen = host ?: return
        val cpuText = cpus.trim()
        val cpuCount = if (cpuText.isEmpty()) null else cpuText.toUIntOrNull()
        if (cpuText.isNotEmpty() && (cpuCount == null || cpuCount == 0u)) {
            scope.launch { snackbar.showSnackbar("\"$cpuText\" is not a number of CPUs.") }
            return
        }
        creating = true
        scope.launch {
            try {
                val made = oracle.connection().createWorkspace(
                    NewWorkspaceRequest(
                        name = name,
                        host = chosen,
                        environment = environment,
                        repositories = repositories.toList(),
                        volumes = volumes.toList(),
                        preset = preset,
                        cpus = cpuCount,
                        memory = memory.trim().ifEmpty { null },
                        gitCredentials = credentials.toList(),
                        secrets = secrets.lineSequence().filter { it.isNotBlank() }.toList(),
                        secretFiles = secretFiles.lineSequence().filter { it.isNotBlank() }.toList(),
                    ),
                )
                if (made.warnings.isNotEmpty()) {
                    snackbar.showSnackbar(made.warnings.joinToString(". ", prefix = "Warning: ", postfix = "."))
                }
                app.navigator.replace(Screen.NewCodespace(oracle.host, made.workspace.name))
            } catch (e: LoomException) {
                snackbar.showSnackbar(e.userMessage())
            } finally {
                creating = false
            }
        }
    }

    Scaffold(
        topBar = { LoomTopBar("New workspace", subtitle = oracle.host, onBack = { app.navigator.pop() }) },
        snackbarHost = { LoomSnackbarHost(snackbar) },
    ) { padding ->
        val loaded = form
        if (loaded == null) {
            Box(Modifier.fillMaxSize().padding(padding).padding(24.dp), Alignment.Center) {
                val down = oracle.state as? LinkState.Down
                when {
                    error != null -> Text(error.orEmpty(), color = MaterialTheme.colorScheme.error)
                    down != null -> Text(down.message, color = MaterialTheme.colorScheme.error)
                    else -> CircularProgressIndicator()
                }
            }
            return@Scaffold
        }
        val hostVolumes = loaded.volumes.filter { it.host == host }.map { it.name }
        Column(
            Modifier.fillMaxSize().padding(padding).imePadding().verticalScroll(rememberScrollState()).padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text("Repositories", style = MaterialTheme.typography.titleSmall, modifier = Modifier.weight(1f))
                TextButton(onClick = { searching = true }) { Text("Add repository") }
            }
            if (repositories.isEmpty()) {
                Text(
                    "No repositories. A workspace needs at least one.",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            Column {
                repositories.forEachIndexed { ix, repository ->
                    CompactListItem(
                        modifier = Modifier.clickable { editing = ix },
                        leadingContent = { LoomIcon(LoomIcons.FolderGit, null, size = 20.dp) },
                        headlineContent = {
                            Text(
                                repository.directory ?: repositoryDirectory(repository.url),
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        },
                        supportingContent = {
                            Text(repositoryDetail(repository), maxLines = 2, overflow = TextOverflow.Ellipsis)
                        },
                        trailingContent = {
                            IconButton(onClick = { repositories.removeAt(ix) }) { LoomIcon(LoomIcons.X, "Remove") }
                        },
                    )
                }
            }
            OutlinedTextField(
                value = name,
                onValueChange = { name = it },
                label = { Text("Name") },
                placeholder = { Text("acme") },
                supportingText = { Text("Lowercase letters, digits, and dashes. Start with a letter.") },
                singleLine = true,
                keyboardOptions = codeKeyboard,
                modifier = Modifier.fillMaxWidth(),
            )
            Text("Host", style = MaterialTheme.typography.titleSmall)
            Box {
                OutlinedButton(onClick = { hostMenu = true }) { Text(host ?: "No host") }
                DropdownMenu(expanded = hostMenu, onDismissRequest = { hostMenu = false }) {
                    for (choice in loaded.hosts) {
                        MenuEntry(
                            if (choice.connected) choice.name else "${choice.name} (offline)",
                            if (choice.name == host) LoomIcons.Check else LoomIcons.Circle,
                            { hostMenu = false },
                        ) {
                            host = choice.name
                            val allowed = loaded.volumes.filter { it.host == choice.name }.map { it.name }.toSet()
                            volumes.removeAll { it.volume !in allowed }
                        }
                    }
                }
            }
            Text(
                "The codespaces of the workspace run on this host.",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            if (loaded.environments.isNotEmpty()) {
                val defaultLabel = loaded.defaultEnvironment?.let { "Default ($it)" } ?: "Default image"
                Text("Environment", style = MaterialTheme.typography.titleSmall)
                Box {
                    OutlinedButton(onClick = { environmentMenu = true }) {
                        Text(environment ?: defaultLabel)
                    }
                    DropdownMenu(expanded = environmentMenu, onDismissRequest = { environmentMenu = false }) {
                        MenuEntry(
                            defaultLabel,
                            if (environment == null) LoomIcons.Check else LoomIcons.Circle,
                            { environmentMenu = false },
                        ) { environment = null }
                        for (choice in loaded.environments) {
                            MenuEntry(
                                choice,
                                if (choice == environment) LoomIcons.Check else LoomIcons.Circle,
                                { environmentMenu = false },
                            ) { environment = choice }
                        }
                    }
                }
            }
            HorizontalDivider()
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text("Volumes (optional)", style = MaterialTheme.typography.titleSmall, modifier = Modifier.weight(1f))
                if (hostVolumes.isNotEmpty()) {
                    TextButton(onClick = { addingVolume = true }) { Text("Add volume") }
                }
            }
            if (hostVolumes.isEmpty()) {
                Text(
                    "This host has no volumes. Make volumes on the Hosts page of the desktop client.",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            Column {
                volumes.forEachIndexed { ix, mount ->
                    CompactListItem(
                        leadingContent = { LoomIcon(LoomIcons.Folder, null, size = 20.dp) },
                        headlineContent = { Text(mount.volume) },
                        supportingContent = {
                            Text(if (mount.readOnly) "${mount.path} · read-only" else mount.path)
                        },
                        trailingContent = {
                            IconButton(onClick = { volumes.removeAt(ix) }) { LoomIcon(LoomIcons.X, "Remove") }
                        },
                    )
                }
            }
            HorizontalDivider()
            Text("Defaults (optional)", style = MaterialTheme.typography.titleSmall)
            Box {
                OutlinedButton(onClick = { presetMenu = true }) { Text(preset ?: "No default preset") }
                DropdownMenu(expanded = presetMenu, onDismissRequest = { presetMenu = false }) {
                    for (choice in loaded.presets) {
                        MenuEntry(
                            choice,
                            if (choice == preset) LoomIcons.Check else LoomIcons.Circle,
                            { presetMenu = false },
                        ) { preset = choice }
                    }
                    MenuEntry(
                        "No default preset",
                        if (preset == null) LoomIcons.Check else LoomIcons.Circle,
                        { presetMenu = false },
                    ) { preset = null }
                }
            }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(
                    value = cpus,
                    onValueChange = { cpus = it },
                    label = { Text("CPUs") },
                    placeholder = { Text("2") },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                    modifier = Modifier.weight(1f),
                )
                OutlinedTextField(
                    value = memory,
                    onValueChange = { memory = it },
                    label = { Text("Memory") },
                    placeholder = { Text("4 GiB") },
                    singleLine = true,
                    keyboardOptions = codeKeyboard,
                    modifier = Modifier.weight(1f),
                )
            }
            Text(
                "A new codespace of the workspace starts with these values.",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            if (loaded.gitCredentials.isNotEmpty() || loaded.secrets.isNotEmpty()) {
                HorizontalDivider()
                Text("Access (optional)", style = MaterialTheme.typography.titleSmall)
                if (loaded.gitCredentials.isNotEmpty()) {
                    Text("Git credentials")
                    for (credential in credentials + loaded.gitCredentials.filterNot { it in credentials }) {
                        val selected = credential in credentials
                        OutlinedButton(onClick = {
                            if (selected) credentials.remove(credential) else credentials.add(credential)
                        }) {
                            LoomIcon(if (selected) LoomIcons.Check else LoomIcons.Circle, null, size = 18.dp)
                            Box(Modifier.width(8.dp))
                            Text(credential)
                        }
                    }
                }
                if (loaded.secrets.isNotEmpty()) {
                    Text("Available secrets: ${loaded.secrets.joinToString(", ")}")
                    OutlinedTextField(
                        value = secrets,
                        onValueChange = { secrets = it },
                        label = { Text("Secret variables") },
                        supportingText = { Text("One VARIABLE=secret-name on each line.") },
                        keyboardOptions = codeKeyboard,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    OutlinedTextField(
                        value = secretFiles,
                        onValueChange = { secretFiles = it },
                        label = { Text("Secret files") },
                        supportingText = { Text("One path=secret-name on each line.") },
                        keyboardOptions = codeKeyboard,
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
            }
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
                Button(enabled = !creating && connected && host != null, onClick = ::create) {
                    if (creating) {
                        CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp)
                        Box(Modifier.width(8.dp))
                    }
                    Text("Create")
                }
            }
        }

        if (searching) {
            RepositorySearchDialog(
                oracle = oracle,
                providers = loaded.providers,
                onAdd = ::add,
                onDismiss = { searching = false },
            )
        }
        editing?.let { ix ->
            val repository = repositories.getOrNull(ix) ?: return@let
            EditRepositoryDialog(
                repository = repository,
                onSave = { repositories[ix] = it },
                onDismiss = { editing = null },
            )
        }
        if (addingVolume) {
            AddVolumeDialog(
                volumes = hostVolumes.filter { name -> volumes.none { it.volume == name } },
                onAdd = { volumes.add(it) },
                onDismiss = { addingVolume = false },
            )
        }
    }
}

@Composable
private fun RepositorySearchDialog(
    oracle: OracleLink,
    providers: List<String>,
    onAdd: (WorkspaceRepository) -> Unit,
    onDismiss: () -> Unit,
) {
    val scope = rememberCoroutineScope()
    var provider by remember { mutableStateOf(providers.firstOrNull()) }
    var query by remember { mutableStateOf("") }
    var result by remember { mutableStateOf<RepositorySearchResult?>(null) }
    var failure by remember { mutableStateOf<String?>(null) }
    var running by remember { mutableStateOf(false) }
    var providerMenu by remember { mutableStateOf(false) }

    fun search() {
        val url = repositoryUrl(query)
        if (url != null) {
            onAdd(WorkspaceRepository(url = url, provider = null, directory = null, baseBranch = null))
            return
        }
        val chosen = provider
        if (chosen == null) {
            failure = "Add a Git provider first, or give the URL of the repository."
            return
        }
        running = true
        failure = null
        scope.launch {
            try {
                result = oracle.connection().searchRepositories(chosen, query)
            } catch (e: LoomException) {
                result = null
                failure = e.userMessage()
            } finally {
                running = false
            }
        }
    }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Add repository") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                if (providers.size > 1) {
                    Box {
                        OutlinedButton(onClick = { providerMenu = true }) { Text(provider ?: "No provider") }
                        DropdownMenu(expanded = providerMenu, onDismissRequest = { providerMenu = false }) {
                            for (choice in providers) {
                                MenuEntry(
                                    choice,
                                    if (choice == provider) LoomIcons.Check else LoomIcons.Circle,
                                    { providerMenu = false },
                                ) { provider = choice }
                            }
                        }
                    }
                }
                OutlinedTextField(
                    value = query,
                    onValueChange = { query = it },
                    label = { Text(provider?.let { "Search $it" } ?: "URL") },
                    placeholder = { Text("owner/name, or a URL") },
                    singleLine = true,
                    keyboardOptions = codeKeyboard.copy(imeAction = ImeAction.Search),
                    keyboardActions = KeyboardActions(onSearch = { search() }),
                    modifier = Modifier.fillMaxWidth(),
                )
                Text(
                    "Search the repositories that the Git credentials of the provider can read, or give the URL of a repository.",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                if (running) LinearProgressIndicator(Modifier.fillMaxWidth())
                for (text in listOfNotNull(failure) + result?.errors.orEmpty()) {
                    Text(text, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.error)
                }
                val found = result
                if (found != null && found.repositories.isEmpty() && found.errors.isEmpty()) {
                    Text("No repositories found.", style = MaterialTheme.typography.bodyMedium)
                }
                if (found != null && found.repositories.isNotEmpty()) {
                    Column(Modifier.heightIn(max = 360.dp).verticalScroll(rememberScrollState())) {
                        for (repository in found.repositories) {
                            val description = repository.description
                            CompactListItem(
                                modifier = Modifier.clickable {
                                    onAdd(
                                        WorkspaceRepository(
                                            url = repository.url,
                                            provider = provider,
                                            directory = null,
                                            baseBranch = null,
                                        ),
                                    )
                                },
                                leadingContent = {
                                    LoomIcon(
                                        if (repository.isPrivate) LoomIcons.Lock else LoomIcons.FolderGit,
                                        if (repository.isPrivate) "private" else null,
                                        size = 20.dp,
                                    )
                                },
                                headlineContent = {
                                    Text("${repository.owner}/${repository.name}", maxLines = 1, overflow = TextOverflow.Ellipsis)
                                },
                                supportingContent = if (description != null) {
                                    { Text(description, maxLines = 2, overflow = TextOverflow.Ellipsis) }
                                } else {
                                    null
                                },
                            )
                        }
                    }
                    if (found.more) {
                        Text(
                            "There are more results. Give a longer query.",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
            }
        },
        confirmButton = {
            TextButton(enabled = !running && query.isNotBlank(), onClick = ::search) {
                Text(if (repositoryUrl(query) != null) "Add" else "Search")
            }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}

@Composable
private fun EditRepositoryDialog(
    repository: WorkspaceRepository,
    onSave: (WorkspaceRepository) -> Unit,
    onDismiss: () -> Unit,
) {
    var directory by remember { mutableStateOf(repository.directory.orEmpty()) }
    var branch by remember { mutableStateOf(repository.baseBranch.orEmpty()) }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Repository") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(repository.url, style = MaterialTheme.typography.bodySmall, fontFamily = FontFamily.Monospace)
                OutlinedTextField(
                    value = directory,
                    onValueChange = { directory = it },
                    label = { Text("Directory") },
                    placeholder = { Text(repositoryDirectory(repository.url)) },
                    supportingText = { Text("The directory of the clone in /workspaces. Empty for the name of the repository.") },
                    singleLine = true,
                    keyboardOptions = codeKeyboard,
                )
                OutlinedTextField(
                    value = branch,
                    onValueChange = { branch = it },
                    label = { Text("Base branch") },
                    placeholder = { Text("main") },
                    supportingText = { Text("Empty for the default branch of the repository.") },
                    singleLine = true,
                    keyboardOptions = codeKeyboard,
                )
            }
        },
        confirmButton = {
            TextButton(onClick = {
                onDismiss()
                onSave(
                    repository.copy(
                        directory = directory.trim().ifEmpty { null },
                        baseBranch = branch.trim().ifEmpty { null },
                    ),
                )
            }) { Text("Save") }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}

@Composable
private fun AddVolumeDialog(
    volumes: List<String>,
    onAdd: (WorkspaceMount) -> Unit,
    onDismiss: () -> Unit,
) {
    var volume by remember { mutableStateOf(volumes.firstOrNull()) }
    var path by remember { mutableStateOf("") }
    var readOnly by remember { mutableStateOf(false) }
    var menu by remember { mutableStateOf(false) }
    val absolute = path.trim().startsWith("/")
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Add volume") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                if (volumes.isEmpty()) {
                    Text("The workspace has all the volumes of the oracle.")
                } else {
                    Box {
                        OutlinedButton(onClick = { menu = true }) { Text(volume ?: "No volume") }
                        DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                            for (choice in volumes) {
                                MenuEntry(choice, if (choice == volume) LoomIcons.Check else LoomIcons.Circle, { menu = false }) {
                                    volume = choice
                                }
                            }
                        }
                    }
                    OutlinedTextField(
                        value = path,
                        onValueChange = { path = it },
                        label = { Text("Path") },
                        placeholder = { Text("/home/dev/.cache") },
                        supportingText = { Text("An absolute path in the codespace. It cannot be in /workspaces.") },
                        isError = path.isNotBlank() && !absolute,
                        singleLine = true,
                        keyboardOptions = codeKeyboard,
                    )
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Checkbox(checked = readOnly, onCheckedChange = { readOnly = it })
                        Text("Read-only")
                    }
                }
            }
        },
        confirmButton = {
            TextButton(
                enabled = volume != null && absolute,
                onClick = {
                    val chosen = volume ?: return@TextButton
                    onDismiss()
                    onAdd(WorkspaceMount(volume = chosen, path = path.trim(), readOnly = readOnly))
                },
            ) { Text("Add") }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}
