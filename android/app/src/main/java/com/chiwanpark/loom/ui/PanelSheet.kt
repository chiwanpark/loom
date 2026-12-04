package com.chiwanpark.loom.ui

import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.isImeVisible
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.SaveableStateHolder
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.chiwanpark.loom.AgentLink
import com.chiwanpark.loom.LoomApplication
import com.chiwanpark.loom.ui.components.LoomChip
import com.chiwanpark.loom.ui.components.SheetHandle

enum class CodespacePanel(val label: String, val icon: Int) {
    CHANGES("Changes", LoomIcons.GitCompare),
    FILES("Files", LoomIcons.Folder),
    PORTS("Ports", LoomIcons.Plug),
    NOTES("Notes", LoomIcons.Notes),
    TASKS("Tasks", LoomIcons.Tasks),
    JOBS("Jobs", LoomIcons.Jobs),
}

@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
fun PanelSheet(
    app: LoomApplication,
    link: AgentLink,
    panel: CodespacePanel,
    session: String?,
    filesPath: String,
    states: SaveableStateHolder,
    job: ULong?,
    onPanel: (CodespacePanel) -> Unit,
    onFilesPath: (String) -> Unit,
    onJob: (ULong?) -> Unit,
    onDismiss: () -> Unit,
) {
    val sheet = rememberModalBottomSheetState()
    val snackbar = remember { SnackbarHostState() }
    val typing = WindowInsets.isImeVisible
    LaunchedEffect(typing) {
        if (typing) sheet.expand()
    }
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheet,
        containerColor = MaterialTheme.colorScheme.surfaceContainerLow,
        dragHandle = { SheetHandle() },
    ) {
        Box(Modifier.fillMaxSize()) {
            Column(Modifier.fillMaxSize()) {
                PanelChips(panel, running = link.runningJobs(), onPanel = onPanel)
                LinkBanner(link.state, onRetry = link::retryNow)
                Box(Modifier.weight(1f).fillMaxWidth()) {
                    val key = when (panel) {
                        CodespacePanel.CHANGES, CodespacePanel.TASKS -> "${panel.name}/$session"
                        else -> panel.name
                    }
                    states.SaveableStateProvider(key) {
                        when (panel) {
                            CodespacePanel.CHANGES -> ChangesPanel(app, link, session)
                            CodespacePanel.FILES -> FilesPanel(app, link, filesPath, onFilesPath)
                            CodespacePanel.PORTS -> PortsPanel(link, snackbar)
                            CodespacePanel.NOTES -> NotesPanel(link, snackbar)
                            CodespacePanel.TASKS -> TasksPanel(link, session, snackbar)
                            CodespacePanel.JOBS -> JobsPanel(link, job, onJob, snackbar)
                        }
                    }
                }
            }
            SnackbarHost(snackbar, Modifier.align(Alignment.BottomCenter))
        }
    }
}

@Composable
fun PanelChips(panel: CodespacePanel, running: Int, onPanel: (CodespacePanel) -> Unit) {
    val scheme = MaterialTheme.colorScheme
    Row(
        Modifier
            .fillMaxWidth()
            .horizontalScroll(rememberScrollState())
            .selectableGroup()
            .padding(horizontal = 12.dp, vertical = 6.dp),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        for (entry in CodespacePanel.entries) {
            val selected = entry == panel
            val count = if (entry == CodespacePanel.JOBS && running > 0) " $running" else ""
            LoomChip(
                entry.label + count,
                icon = entry.icon,
                onClick = { onPanel(entry) },
                container = if (selected) scheme.secondaryContainer else scheme.surfaceContainerHigh,
                content = if (selected) scheme.onSecondaryContainer else scheme.onSurfaceVariant,
                modifier = Modifier.heightIn(min = 36.dp).semantics { this.selected = selected },
            )
        }
    }
}

@Composable
fun PanelHeader(
    text: String?,
    isPath: Boolean = false,
    leading: (@Composable () -> Unit)? = null,
    actions: @Composable RowScope.() -> Unit,
) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = 48.dp).padding(start = if (leading == null) 16.dp else 4.dp, end = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        leading?.invoke()
        if (text != null) {
            Text(
                text,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 1,
                overflow = if (isPath) TextOverflow.StartEllipsis else TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
        } else {
            Spacer(Modifier.weight(1f))
        }
        actions()
    }
}
