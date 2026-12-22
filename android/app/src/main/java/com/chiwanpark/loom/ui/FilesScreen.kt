package com.chiwanpark.loom.ui

import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.IconButton
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.chiwanpark.loom.AgentLink
import com.chiwanpark.loom.LinkState
import com.chiwanpark.loom.LoomApplication
import com.chiwanpark.loom.Screen
import com.chiwanpark.loom.core.EntryKind
import com.chiwanpark.loom.core.FileEntry
import com.chiwanpark.loom.userMessage

/** Something a screen asks the agent for: on its way, there, or why it is not. */
sealed interface Loaded<out T> {
    data object Loading : Loaded<Nothing>

    data class Ready<T>(val value: T) : Loaded<T>

    data class Failed(val message: String) : Loaded<Nothing>
}

/**
 * What `load` gets from the agent, asked for once the link is up and again
 * when `reload` grows. What came before stays shown while it reloads.
 */
@Composable
fun <T> rememberLoaded(link: AgentLink, reload: Int, vararg keys: Any?, load: suspend () -> T): Loaded<T> {
    var state by remember(link, *keys) { mutableStateOf<Loaded<T>>(Loaded.Loading) }
    val connected = link.state == LinkState.Connected
    LaunchedEffect(link, connected, reload, *keys) {
        if (!connected) return@LaunchedEffect
        state = try {
            Loaded.Ready(load())
        } catch (e: kotlinx.coroutines.CancellationException) {
            throw e
        } catch (e: Exception) {
            Loaded.Failed(e.userMessage())
        }
    }
    return state
}

/** A loading indicator, or a message with a retry button, while `loaded` is not ready. */
@Composable
fun <T> LoadedContent(loaded: Loaded<T>, onRetry: () -> Unit, content: @Composable (T) -> Unit) {
    when (loaded) {
        Loaded.Loading -> Box(Modifier.fillMaxSize(), Alignment.Center) { CircularProgressIndicator() }
        is Loaded.Failed -> CenteredMessage(loaded.message, error = true) {
            TextButton(onClick = onRetry) { Text("Retry") }
        }
        is Loaded.Ready -> content(loaded.value)
    }
}

@Composable
fun CenteredMessage(text: String, error: Boolean = false, action: @Composable () -> Unit = {}) {
    Box(Modifier.fillMaxSize().padding(32.dp), Alignment.Center) {
        Column(horizontalAlignment = Alignment.CenterHorizontally) {
            Text(
                text,
                style = MaterialTheme.typography.bodyLarge,
                color = if (error) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant,
            )
            action()
        }
    }
}

/** A size in bytes the way people read it: 812 B, 4.2 KB, 13 MB. */
fun formatSize(bytes: ULong): String {
    val value = bytes.toDouble()
    return when {
        value < 1024 -> "$bytes B"
        value < 1024 * 1024 -> "%.1f KB".format(value / 1024)
        value < 1024.0 * 1024 * 1024 -> "%.1f MB".format(value / (1024 * 1024))
        else -> "%.1f GB".format(value / (1024.0 * 1024 * 1024))
    }
}

const val TEMP_DIRECTORY = "/tmp"

val TempEntry = FileEntry(
    name = TEMP_DIRECTORY,
    path = TEMP_DIRECTORY,
    kind = EntryKind.DIRECTORY,
    symlink = false,
    size = 0uL,
    ignored = false,
)

fun showsTemp(workspace: String?, path: String): Boolean =
    path.isEmpty() && (workspace == null || relativeTo(workspace, TEMP_DIRECTORY) == null)

fun isEntryName(name: String): Boolean = name.trim() !in setOf("", ".", "..") && '/' !in name

/** The workspace path for a screen's subtitle: the agent's workspace, then `path` in it. */
internal fun pathSubtitle(link: AgentLink, path: String): String? {
    if (path.startsWith('/')) return path
    val workspace = link.workspace ?: return path.ifEmpty { null }
    return if (path.isEmpty()) workspace else "${workspace.trimEnd('/')}/$path"
}

/**
 * A directory of the agent's workspace or in `/tmp`: its directories, then
 * its files. An empty `path` is the top directory; `onPath` opens another
 * directory.
 */
@Composable
fun FilesPanel(
    app: LoomApplication,
    link: AgentLink,
    path: String,
    onPath: (String) -> Unit,
    snackbar: SnackbarHostState,
) {
    val scope = rememberCoroutineScope()
    var reload by remember { mutableIntStateOf(0) }
    var creating by remember { mutableStateOf(false) }
    var deleting by remember { mutableStateOf<FileEntry?>(null) }
    val listing = rememberLoaded(link, reload, path) { link.connection().listDirectory(path) }
    val download = rememberDownload(app, link)

    fun change(action: suspend () -> Unit) = scope.attempt(snackbar) {
        try {
            action()
        } finally {
            reload++
        }
    }

    Column(Modifier.fillMaxSize()) {
        PanelHeader(pathSubtitle(link, path), isPath = true, leading = if (path.isEmpty()) {
            null
        } else {
            { IconButton(onClick = { onPath(path.substringBeforeLast('/', "")) }) { LoomIcon(LoomIcons.Back, "Up") } }
        }) {
            IconButton(onClick = { creating = true }) { LoomIcon(LoomIcons.FolderPlus, "New directory") }
            IconButton(onClick = { reload++ }) { LoomIcon(LoomIcons.Refresh, "Refresh") }
        }
        LoadedContent(listing, onRetry = { reload++ }) { directory ->
            val temp = showsTemp(link.workspace, path)
            if (directory.entries.isEmpty() && !temp) {
                CenteredMessage("This directory is empty.")
                return@LoadedContent
            }
            LazyColumn(Modifier.fillMaxSize()) {
                items(directory.entries, key = { it.name }) { entry ->
                    EntryRow(
                        entry,
                        downloading = app.downloads.running(link, entry.path),
                        onDownload = { download(entry.path) },
                        onCancelDownload = { app.downloads.cancel(link, entry.path) },
                        onDelete = { deleting = entry },
                        onOpen = {
                            when (entry.kind) {
                                EntryKind.DIRECTORY -> onPath(entry.path)
                                EntryKind.FILE ->
                                    app.navigator.push(Screen.File(link.host, link.instance, entry.path))
                                EntryKind.OTHER -> {}
                            }
                        },
                    )
                    HorizontalDivider()
                }
                if (directory.truncated) {
                    item(key = "truncated") {
                        ListNote("Showing the first ${directory.entries.size} entries.")
                    }
                }
                if (temp) {
                    if (directory.entries.isEmpty()) {
                        item(key = "empty") { ListNote("The workspace is empty.") }
                    }
                    item(key = TEMP_DIRECTORY) {
                        EntryRow(
                            TempEntry,
                            downloading = false,
                            onDownload = {},
                            onCancelDownload = {},
                            onDelete = null,
                            onOpen = { onPath(TEMP_DIRECTORY) },
                        )
                        HorizontalDivider()
                    }
                }
            }
        }
    }

    if (creating) {
        TextInputDialog(
            title = "New directory",
            initial = "",
            label = "Name",
            confirm = "Create",
            onConfirm = { name ->
                val target = if (path.isEmpty()) name.trim() else "$path/${name.trim()}"
                change { link.connection().createDirectory(target) }
            },
            onDismiss = { creating = false },
            valid = ::isEntryName,
        )
    }
    deleting?.let { entry ->
        val (title, text) = deleteQuestion(entry)
        ConfirmDialog(
            title = title,
            text = text,
            confirm = "Delete",
            onConfirm = { change { link.connection().deletePath(entry.path) } },
            onDismiss = { deleting = null },
        )
    }
}

private fun deleteQuestion(entry: FileEntry): Pair<String, String> = when {
    entry.symlink ->
        "Delete the link?" to "This deletes ${entry.path}, but not what it links to. You cannot undo this."
    entry.kind == EntryKind.DIRECTORY ->
        "Delete the directory?" to "This deletes ${entry.path} and everything in it. You cannot undo this."
    else -> "Delete the file?" to "This deletes ${entry.path}. You cannot undo this."
}

@Composable
private fun ListNote(text: String) {
    Text(
        text,
        style = MaterialTheme.typography.bodySmall,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = Modifier.padding(horizontal = LoomSpacing.edge, vertical = 12.dp),
    )
}

@Composable
fun EntryRow(
    entry: FileEntry,
    downloading: Boolean,
    onDownload: () -> Unit,
    onCancelDownload: () -> Unit,
    onDelete: (() -> Unit)?,
    onOpen: () -> Unit,
) {
    var menu by remember { mutableStateOf(false) }
    val icon = when (entry.kind) {
        EntryKind.DIRECTORY -> if (entry.symlink) LoomIcons.FolderSymlink else LoomIcons.Folder
        EntryKind.FILE -> if (entry.symlink) LoomIcons.FileSymlink else LoomIcons.File
        EntryKind.OTHER -> LoomIcons.File
    }
    val detail = when (entry.kind) {
        EntryKind.FILE -> formatSize(entry.size)
        EntryKind.DIRECTORY -> null
        EntryKind.OTHER -> "Not a file or directory"
    }
    Box {
        CompactListItem(
            // What git ignores is dimmed, as on the desktop.
            modifier = Modifier
                .combinedClickable(
                    enabled = entry.kind != EntryKind.OTHER || onDelete != null,
                    onLongClickLabel = "Open the menu",
                    onLongClick = onDelete?.let { { menu = true } },
                    onClick = onOpen,
                )
                .alpha(if (entry.ignored || entry.kind == EntryKind.OTHER) 0.5f else 1f),
            leadingContent = {
                LoomIcon(
                    icon,
                    null,
                    size = 20.dp,
                    tint = if (entry.kind == EntryKind.DIRECTORY) MaterialTheme.colorScheme.primary else LocalContentColor.current,
                )
            },
            headlineContent = { Text(entry.name, maxLines = 1, overflow = TextOverflow.MiddleEllipsis) },
            supportingContent = detail?.let { { Text(it, color = MaterialTheme.colorScheme.onSurfaceVariant) } },
            trailingContent = when (entry.kind) {
                EntryKind.DIRECTORY -> {
                    {
                        Box(Modifier.width(48.dp), contentAlignment = Alignment.Center) {
                            LoomIcon(LoomIcons.ChevronRight, null, size = 20.dp, tint = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                    }
                }
                EntryKind.FILE -> {
                    { DownloadButton(downloading, onDownload, onCancelDownload, iconSize = 20.dp) }
                }
                EntryKind.OTHER -> null
            },
        )
        if (onDelete != null) {
            DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                MenuEntry("Delete", LoomIcons.Trash, onClose = { menu = false }, onClick = onDelete)
            }
        }
    }
}

/** A button that turns line wrapping of code on and off, lit while it is on. */
@Composable
fun WrapButton(app: LoomApplication) {
    val wrap = app.settings.wrapCode
    IconButton(onClick = { app.settings.updateWrapCode(!wrap) }) {
        LoomIcon(
            LoomIcons.WrapText,
            if (wrap) "Don't wrap long lines" else "Wrap long lines",
            tint = if (wrap) MaterialTheme.colorScheme.primary else LocalContentColor.current,
        )
    }
}

/**
 * A file of the agent's workspace, highlighted for its language, to read;
 * images and PDF files show in the media viewer instead.
 */
@Composable
fun FileScreen(app: LoomApplication, link: AgentLink, path: String) {
    mediaKindOf(path)?.let { kind ->
        MediaScreen(app, link, path, kind)
        return
    }
    val snackbar = remember { SnackbarHostState() }
    var reload by remember { mutableIntStateOf(0) }
    val file = rememberLoaded(link, reload, path) { link.connection().readFile(path) }
    val colors = SyntaxColors.current

    Scaffold(
        topBar = {
            LoomTopBar(
                path.substringAfterLast('/'),
                subtitle = pathSubtitle(link, path),
                subtitleIsPath = true,
                onBack = { app.navigator.pop() },
            ) {
                WrapButton(app)
                DownloadAction(app, link, path)
                IconButton(onClick = { reload++ }) { LoomIcon(LoomIcons.Refresh, "Reload") }
            }
        },
        snackbarHost = { LoomSnackbarHost(snackbar) },
    ) { padding ->
        Column(Modifier.fillMaxSize().padding(padding)) {
            LinkBanner(link.state, onRetry = link::retryNow)
            LoadedContent(file, onRetry = { reload++ }) { view ->
                val notes = buildList {
                    add(view.language ?: "Plain text")
                    add(formatSize(view.size))
                    if (view.truncated) add("only the first ${view.lines.size} lines")
                    if (view.invalidUtf8) add("not all UTF-8")
                }
                Text(
                    notes.joinToString(" · "),
                    style = MaterialTheme.typography.bodySmall,
                    color = if (view.truncated || view.invalidUtf8) {
                        LoomColors.warning
                    } else {
                        MaterialTheme.colorScheme.onSurfaceVariant
                    },
                    modifier = Modifier.fillMaxWidth().padding(horizontal = LoomSpacing.edge, vertical = 2.dp),
                )
                when {
                    view.binary -> CenteredMessage("This is a binary file, which Loom does not show.")
                    view.lines.isEmpty() -> CenteredMessage("This file is empty.")
                    else -> {
                        val digits = view.lines.size.toString().length
                        val widest = remember(view) { view.lines.maxOf { columns(it.text) } }
                        CodeList(
                            count = view.lines.size,
                            widest = widest,
                            gutterColumns = digits,
                            wrap = app.settings.wrapCode,
                            content = view to colors,
                            modifier = Modifier.fillMaxSize(),
                            gutter = { index -> LineNumber(index + 1, digits) },
                        ) { index ->
                            val line = view.lines[index]
                            highlighted(line.text, line.spans, colors)
                        }
                    }
                }
            }
        }
    }
}
