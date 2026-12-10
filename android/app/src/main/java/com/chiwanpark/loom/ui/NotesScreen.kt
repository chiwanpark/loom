package com.chiwanpark.loom.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.IconButton
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.listSaver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import com.chiwanpark.loom.AgentLink
import com.chiwanpark.loom.LinkState
import com.chiwanpark.loom.core.TaskEdit
import com.chiwanpark.loom.core.TaskItem
import com.chiwanpark.loom.core.TaskState
import com.chiwanpark.loom.userMessage
import kotlin.math.roundToInt

@Stable
class NotesState(
    text: String? = null,
    saved: String = "",
    version: String = "",
    maxBytes: Long = 0,
    changedOnAgent: Boolean = false,
    directory: String = "",
) {
    var text by mutableStateOf(text)
    var saved by mutableStateOf(saved)
    var version by mutableStateOf(version)
    var maxBytes by mutableLongStateOf(maxBytes)
    var changedOnAgent by mutableStateOf(changedOnAgent)
    var directory by mutableStateOf(directory)
    var saving by mutableStateOf(false)
    var reload by mutableIntStateOf(0)
    var takeTheirs = false

    val dirty: Boolean get() = text.let { it != null && it != saved }

    val size: Long get() = text?.encodeToByteArray()?.size?.toLong() ?: 0

    val tooLarge: Boolean get() = text != null && maxBytes > 0 && size > maxBytes

    fun loadTheirs() {
        takeTheirs = true
        reload++
    }

    companion object {
        val Saver = listSaver<NotesState, Any?>(
            save = { listOf(it.text, it.saved, it.version, it.maxBytes, it.changedOnAgent, it.directory) },
            restore = {
                NotesState(
                    it[0] as String?,
                    it[1] as String,
                    it[2] as String,
                    it[3] as Long,
                    it[4] as Boolean,
                    it[5] as String,
                )
            },
        )
    }
}

@Composable
fun rememberNotesState(): NotesState = rememberSaveable(saver = NotesState.Saver) { NotesState() }

@Composable
fun NotesActions(link: AgentLink, state: NotesState, snackbar: SnackbarHostState) {
    val scope = rememberCoroutineScope()
    var discarding by remember { mutableStateOf(false) }
    val connected = link.state == LinkState.Connected
    IconButton(
        enabled = connected && state.text != null,
        onClick = { if (state.dirty) discarding = true else state.loadTheirs() },
    ) {
        LoomIcon(
            LoomIcons.Refresh,
            if (state.changedOnAgent) "Load the agent's notes" else "Reload the notes",
            tint = if (state.changedOnAgent && connected) LoomColors.warning else LocalContentColor.current,
        )
    }
    IconButton(
        enabled = connected && state.dirty && !state.saving && !state.tooLarge,
        onClick = {
            val toSave = state.text ?: return@IconButton
            state.saving = true
            scope.attempt(snackbar) {
                try {
                    val directory = state.directory.ifEmpty { null }
                    state.version = link.connection().writeNotes(directory, toSave, state.version)
                    state.saved = toSave
                    state.changedOnAgent = false
                } finally {
                    state.saving = false
                }
            }
        },
    ) { LoomIcon(LoomIcons.Save, "Save the notes") }
    if (discarding) {
        ConfirmDialog(
            title = "Discard your changes?",
            text = "Reloading the notes throws away the changes you have not saved.",
            confirm = "Discard and reload",
            onConfirm = { state.loadTheirs() },
            onDismiss = { discarding = false },
        )
    }
}

/**
 * The notes of `directory`, or of the workspace: the knowledge that the
 * sessions in it share, in an editor with line numbers like the file viewer.
 * The user can edit them too; `state` keeps an unsaved edit while another tab
 * shows, and the notes do not follow `directory` until it is saved.
 */
@Composable
fun NotesPanel(link: AgentLink, state: NotesState, directory: String?, snackbar: SnackbarHostState) {
    val connected = link.state == LinkState.Connected

    LaunchedEffect(link, connected, state.reload, directory, state.dirty) {
        if (!connected) return@LaunchedEffect
        try {
            val draft = state.text
            val asked = if (draft != null && draft != state.saved && state.directory.isNotEmpty()) {
                state.directory
            } else {
                directory
            }
            val notes = link.connection().notes(asked)
            state.maxBytes = notes.maxBytes.toLong()
            val moved = notes.directory != state.directory
            if (state.takeTheirs || draft == null || draft == state.saved || moved) {
                state.text = notes.text
                state.saved = notes.text
                state.version = notes.version
                state.directory = notes.directory
                state.changedOnAgent = false
            } else if (notes.version != state.version) {
                state.changedOnAgent = true
            }
            state.takeTheirs = false
        } catch (e: Exception) {
            if (e is kotlinx.coroutines.CancellationException) throw e
            snackbar.showSnackbar(e.userMessage())
        }
    }
    LaunchedEffect(link) {
        link.notesChanged.collect { (changedDirectory, changed) ->
            if (changedDirectory != state.directory || changed == state.version) return@collect
            // Unsaved edits stay; the user picks between them and the agent's.
            if (state.text == state.saved) state.reload++ else state.changedOnAgent = true
        }
    }

    NotesContent(state)
}

@Composable
internal fun NotesContent(state: NotesState) {
    val current = state.text
    if (current == null) {
        Box(Modifier.fillMaxSize(), Alignment.Center) { CircularProgressIndicator() }
        return
    }
    Column(Modifier.fillMaxSize()) {
        val status = buildList {
            if (state.directory.isNotEmpty()) add(state.directory)
            add(
                if (state.maxBytes > 0) {
                    "${formatSize(state.size.toULong())} of ${formatSize(state.maxBytes.toULong())}"
                } else {
                    formatSize(state.size.toULong())
                },
            )
            if (state.saving) add("saving…") else if (state.dirty) add("not saved")
            if (state.changedOnAgent) add("changed on the agent")
        }
        Text(
            status.joinToString(" · "),
            style = MaterialTheme.typography.bodySmall,
            color = when {
                state.tooLarge -> MaterialTheme.colorScheme.error
                state.changedOnAgent -> LoomColors.warning
                else -> MaterialTheme.colorScheme.onSurfaceVariant
            },
            modifier = Modifier.fillMaxWidth().padding(horizontal = LoomSpacing.edge, vertical = 2.dp),
        )
        NotesEditor(current, onChange = { state.text = it }, Modifier.weight(1f).fillMaxWidth())
    }
}

@Composable
private fun NotesEditor(text: String, onChange: (String) -> Unit, modifier: Modifier = Modifier) {
    val style = codeStyle()
    val density = LocalDensity.current
    val measurer = rememberTextMeasurer()
    val starts = remember(text) {
        buildList {
            add(0)
            text.forEachIndexed { index, char -> if (char == '\n') add(index + 1) }
        }
    }
    val digits = starts.size.toString().length
    val charWidth = remember(style, density) { measurer.measure("0", style).size.width }
    val gutter = with(density) { (charWidth * digits).toDp() } + 10.dp
    val end = 8.dp
    BoxWithConstraints(modifier) {
        val fieldWidth = with(density) { (maxWidth - gutter - end).roundToPx() }.coerceAtLeast(1)
        val layout = remember(text, style, fieldWidth) {
            measurer.measure(text, style, constraints = Constraints(maxWidth = fieldWidth))
        }
        Row(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(end = end)) {
            Box(Modifier.width(gutter).height(with(density) { layout.size.height.toDp() })) {
                starts.forEachIndexed { index, start ->
                    val top = layout.getLineTop(layout.getLineForOffset(start)).roundToInt()
                    Box(Modifier.offset { IntOffset(0, top) }) { LineNumber(index + 1, digits) }
                }
            }
            BasicTextField(
                value = text,
                onValueChange = onChange,
                modifier = Modifier.weight(1f),
                textStyle = style.copy(color = MaterialTheme.colorScheme.onSurface),
                cursorBrush = SolidColor(MaterialTheme.colorScheme.primary),
                decorationBox = { inner ->
                    Box {
                        if (text.isEmpty()) {
                            Text(
                                "No notes yet. All sessions in this directory share them.",
                                style = style,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                        inner()
                    }
                },
            )
        }
    }
}

/** A session's task list: the plan the agent works through. Without a session, the panel says so. */
@Composable
fun TasksPanel(link: AgentLink, session: String?, snackbar: SnackbarHostState) {
    if (session == null) {
        CenteredMessage("Open a session to see its tasks.")
        return
    }
    val scope = rememberCoroutineScope()
    var tasks by remember(session) { mutableStateOf<List<TaskItem>?>(null) }
    var adding by remember { mutableStateOf("") }
    var editing by remember { mutableStateOf<TaskItem?>(null) }
    val connected = link.state == LinkState.Connected

    LaunchedEffect(link, connected, session) {
        if (!connected) return@LaunchedEffect
        try {
            tasks = link.connection().tasks(session)
        } catch (e: Exception) {
            if (e is kotlinx.coroutines.CancellationException) throw e
            snackbar.showSnackbar(e.userMessage())
        }
    }
    LaunchedEffect(link, session) {
        link.tasksChanged.collect { (changed, list) -> if (changed == session) tasks = list }
    }
    fun update(vararg edits: TaskEdit) = scope.attempt(snackbar) {
        tasks = link.connection().updateTasks(session, edits.toList())
    }

    Column(Modifier.fillMaxSize()) {
        PanelHeader(link.conversation(session).title.ifEmpty { "Session" }) {}
        val list = tasks
        Box(Modifier.weight(1f).fillMaxWidth()) {
            when {
                list == null -> CircularProgressIndicator(Modifier.align(Alignment.Center))
                list.isEmpty() -> Text(
                    "No tasks yet.",
                    modifier = Modifier.align(Alignment.Center),
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                else -> LazyColumn(Modifier.fillMaxSize()) {
                    items(list, key = { it.id.toLong() }) { task ->
                        TaskRow(
                            task,
                            onCycle = { update(TaskEdit.Update(task.id, null, nextState(task.state))) },
                            onEdit = { editing = task },
                            onRemove = { update(TaskEdit.Remove(task.id)) },
                        )
                        HorizontalDivider()
                    }
                }
            }
        }
        Row(
            Modifier.fillMaxWidth().padding(start = LoomSpacing.edge, end = 4.dp, top = 4.dp, bottom = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            CompactTextField(
                value = adding,
                onValueChange = { adding = it },
                placeholder = "New task",
                maxLines = 1,
                modifier = Modifier.weight(1f),
            )
            IconButton(
                enabled = connected && adding.isNotBlank(),
                onClick = {
                    update(TaskEdit.Add(adding.trim(), TaskState.CREATED))
                    adding = ""
                },
            ) { LoomIcon(LoomIcons.Plus, "Add the task") }
        }
    }

    editing?.let { task ->
        TextInputDialog(
            title = "Edit task #${task.id}",
            initial = task.text,
            label = "Task",
            confirm = "Save",
            onConfirm = { text -> if (text.isNotBlank()) update(TaskEdit.Update(task.id, text.trim(), null)) },
            onDismiss = { editing = null },
        )
    }
}

@Composable
private fun TaskRow(task: TaskItem, onCycle: () -> Unit, onEdit: () -> Unit, onRemove: () -> Unit) {
    var menu by remember { mutableStateOf(false) }
    CompactListItem(
        leadingContent = {
            IconButton(onClick = onCycle) {
                LoomIcon(
                    when (task.state) {
                        TaskState.CREATED -> LoomIcons.Circle
                        TaskState.IN_PROGRESS -> LoomIcons.CircleDot
                        TaskState.DONE -> LoomIcons.CircleCheck
                    },
                    taskStateLabel(task.state),
                    tint = when (task.state) {
                        TaskState.IN_PROGRESS -> MaterialTheme.colorScheme.primary
                        TaskState.DONE -> LoomColors.success
                        TaskState.CREATED -> MaterialTheme.colorScheme.onSurfaceVariant
                    },
                )
            }
        },
        overlineContent = { Text("#${task.id}") },
        headlineContent = {
            Text(
                task.text,
                textDecoration = if (task.state == TaskState.DONE) TextDecoration.LineThrough else null,
            )
        },
        trailingContent = {
            Box {
                IconButton(onClick = { menu = true }) { LoomIcon(LoomIcons.More, "More") }
                DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                    val close = { menu = false }
                    MenuEntry("Edit", LoomIcons.Pencil, close, onEdit)
                    MenuEntry("Remove", LoomIcons.Trash, close, onRemove)
                }
            }
        },
    )
}

private fun nextState(state: TaskState): TaskState = when (state) {
    TaskState.CREATED -> TaskState.IN_PROGRESS
    TaskState.IN_PROGRESS -> TaskState.DONE
    TaskState.DONE -> TaskState.CREATED
}

private fun taskStateLabel(state: TaskState): String = when (state) {
    TaskState.CREATED -> "To do"
    TaskState.IN_PROGRESS -> "In progress"
    TaskState.DONE -> "Done"
}
