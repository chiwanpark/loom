package com.chiwanpark.loom.ui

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
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.PrimaryScrollableTabRow
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Tab
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.SaveableStateHolder
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.chiwanpark.loom.AgentLink
import com.chiwanpark.loom.LoomApplication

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
    ModalBottomSheet(onDismissRequest = onDismiss, sheetState = sheet) {
        Box(Modifier.fillMaxSize()) {
            Column(Modifier.fillMaxSize()) {
                PrimaryScrollableTabRow(selectedTabIndex = panel.ordinal, edgePadding = 0.dp) {
                    for (entry in CodespacePanel.entries) {
                        val running = if (entry == CodespacePanel.JOBS) link.runningJobs() else 0
                        Tab(
                            selected = entry == panel,
                            onClick = { onPanel(entry) },
                            text = {
                                Text(if (running > 0) "${entry.label} $running" else entry.label, maxLines = 1)
                            },
                        )
                    }
                }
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
