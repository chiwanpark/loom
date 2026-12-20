package com.chiwanpark.loom.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.chiwanpark.loom.AgentLink
import com.chiwanpark.loom.core.EntryKind
import com.chiwanpark.loom.ui.components.ButtonStyle
import com.chiwanpark.loom.ui.components.IconAction
import com.chiwanpark.loom.ui.components.LoomButton
import com.chiwanpark.loom.ui.components.LoomSheet
import com.chiwanpark.loom.ui.components.SheetRow
import com.chiwanpark.loom.ui.components.SheetTitle

fun relativeTo(root: String, path: String): String? {
    if (!path.startsWith('/')) return path.trim('/')
    val base = root.trimEnd('/')
    val trimmed = path.trimEnd('/')
    if (!trimmed.startsWith(base)) return null
    val rest = trimmed.substring(base.length)
    if (rest.isEmpty()) return ""
    return if (rest.startsWith('/')) rest.substring(1) else null
}

fun workspacePath(root: String, relative: String): String =
    if (relative.isEmpty()) root else "${root.trimEnd('/')}/$relative"

@Composable
fun DirectoryPickerSheet(
    link: AgentLink,
    title: String,
    description: String,
    start: String?,
    confirm: String,
    onPick: (String) -> Unit,
    onDismiss: () -> Unit,
    fields: (@Composable () -> Unit)? = null,
) {
    val root = link.workspace ?: "/workspaces"
    var current by remember { mutableStateOf(start?.let { relativeTo(root, it) }.orEmpty()) }
    var reload by remember { mutableIntStateOf(0) }
    val listing = rememberLoaded(link, reload, current) { link.connection().listDirectory(current) }
    LoomSheet(onDismiss) {
        DirectoryChoices(
            title = title,
            description = description,
            path = workspacePath(root, current),
            atRoot = current.isEmpty(),
            directories = (listing as? Loaded.Ready)?.value?.entries
                ?.filter { it.kind == EntryKind.DIRECTORY && !it.name.startsWith('.') }
                ?.map { it.name },
            error = (listing as? Loaded.Failed)?.message,
            confirm = confirm,
            onOpen = { name -> current = if (current.isEmpty()) name else "$current/$name" },
            onUp = { current = current.substringBeforeLast('/', "") },
            onRetry = { reload++ },
            onConfirm = {
                onDismiss()
                onPick(workspacePath(root, current))
            },
            fields = fields,
        )
    }
}

@Composable
fun NewSessionSheet(
    link: AgentLink,
    onCreate: (directory: String, name: String?, branch: String?) -> Unit,
    onDismiss: () -> Unit,
) {
    var name by rememberSaveable { mutableStateOf("") }
    var branch by rememberSaveable { mutableStateOf("") }
    DirectoryPickerSheet(
        link = link,
        title = "New session",
        description = NEW_SESSION_DESCRIPTION,
        start = null,
        confirm = "Create",
        onPick = { directory ->
            onCreate(directory, name.trim().ifEmpty { null }, branch.trim().ifEmpty { null })
        },
        onDismiss = onDismiss,
        fields = { NewSessionFields(name, { name = it }, branch, { branch = it }) },
    )
}

const val NEW_SESSION_DESCRIPTION =
    "The session works in the directory. With a branch, it works in a new git worktree of the repository."

@Composable
fun NewSessionFields(
    name: String,
    onName: (String) -> Unit,
    branch: String,
    onBranch: (String) -> Unit,
) {
    Column(
        Modifier.fillMaxWidth().padding(horizontal = LoomSpacing.sheetEdge, vertical = 8.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        OutlinedTextField(
            value = name,
            onValueChange = onName,
            label = { Text("Name") },
            placeholder = { Text("From the first message") },
            singleLine = true,
            keyboardOptions = KeyboardOptions(
                capitalization = KeyboardCapitalization.Sentences,
                imeAction = ImeAction.Next,
            ),
            modifier = Modifier.fillMaxWidth(),
        )
        OutlinedTextField(
            value = branch,
            onValueChange = onBranch,
            label = { Text("Worktree branch") },
            placeholder = { Text("None") },
            singleLine = true,
            keyboardOptions = KeyboardOptions(
                capitalization = KeyboardCapitalization.None,
                autoCorrectEnabled = false,
                keyboardType = KeyboardType.Ascii,
                imeAction = ImeAction.Done,
            ),
            modifier = Modifier.fillMaxWidth(),
        )
    }
}

@Composable
fun ColumnScope.DirectoryChoices(
    title: String,
    description: String,
    path: String,
    atRoot: Boolean,
    directories: List<String>?,
    error: String?,
    confirm: String,
    onOpen: (String) -> Unit,
    onUp: () -> Unit,
    onRetry: () -> Unit,
    onConfirm: () -> Unit,
    fields: (@Composable () -> Unit)? = null,
) {
    SheetTitle(title, subtitle = description)
    Row(
        Modifier.fillMaxWidth().padding(start = LoomSpacing.sheetEdge - 8.dp, end = LoomSpacing.sheetEdge, top = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        IconAction(LoomIcons.FolderUp, "Parent directory", onUp, enabled = !atRoot)
        Text(
            path,
            style = MaterialTheme.typography.bodyMedium,
            fontFamily = FontFamily.Monospace,
            maxLines = 1,
            overflow = TextOverflow.StartEllipsis,
            modifier = Modifier.weight(1f),
        )
    }
    HorizontalDivider(Modifier.padding(top = 4.dp))
    Box(
        Modifier.fillMaxWidth()
            .weight(1f, fill = false)
            .height(if (fields == null) 320.dp else 240.dp),
    ) {
        when {
            error != null -> CenteredMessage(error, error = true) {
                LoomButton("Retry", onRetry, style = ButtonStyle.Plain)
            }
            directories == null -> Box(Modifier.matchParentSize(), Alignment.Center) {
                CircularProgressIndicator()
            }
            directories.isEmpty() -> CenteredMessage("No directories in this directory.")
            else -> LazyColumn(Modifier.fillMaxWidth().padding(top = 4.dp)) {
                items(directories, key = { it }) { name ->
                    SheetRow(name, null, onClick = { onOpen(name) }, icon = LoomIcons.Folder)
                }
            }
        }
    }
    HorizontalDivider()
    fields?.invoke()
    Row(
        Modifier.fillMaxWidth().padding(horizontal = LoomSpacing.sheetEdge, vertical = 12.dp),
        horizontalArrangement = Arrangement.End,
    ) {
        LoomButton(confirm, onConfirm)
    }
}
