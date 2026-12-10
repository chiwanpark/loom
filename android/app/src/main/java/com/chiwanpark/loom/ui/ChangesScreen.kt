package com.chiwanpark.loom.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import com.chiwanpark.loom.AgentLink
import com.chiwanpark.loom.LoomApplication
import com.chiwanpark.loom.Screen
import com.chiwanpark.loom.core.ChangeKind
import com.chiwanpark.loom.core.DiffKind
import com.chiwanpark.loom.core.DiffView
import com.chiwanpark.loom.core.GitChanges
import com.chiwanpark.loom.core.SessionChange
import com.chiwanpark.loom.ui.components.Choice
import com.chiwanpark.loom.ui.components.ChoiceChips
import com.chiwanpark.loom.ui.components.IconAction
import kotlinx.coroutines.launch

/**
 * What changed in the session's working directory: its uncommitted changes in
 * git, with the files this session changed marked, and the files this session
 * changed with its tool calls, as the desktop's Changes panel shows them.
 * Without a session, only the uncommitted changes of the workspace show.
 */
@Composable
fun ChangesPanel(app: LoomApplication, link: AgentLink, session: String?) {
    var reload by remember { mutableIntStateOf(0) }
    val directory = link.sessionDirectory(session)
    val git = rememberLoaded(link, reload, directory) { link.connection().gitChanges(directory) }
    val touched = rememberLoaded(link, reload, session) {
        session?.let { link.connection().sessionChanges(it) }.orEmpty()
    }
    // Until the user picks a tab, a workspace without git opens on the session's changes.
    var picked by rememberSaveable { mutableIntStateOf(-1) }
    val gitChanges = (git as? Loaded.Ready)?.value
    val sessionChanges = (touched as? Loaded.Ready)?.value
    val tab = when {
        session == null -> 0
        picked >= 0 -> picked
        gitChanges?.repository == false -> 1
        else -> 0
    }

    Column(Modifier.fillMaxSize()) {
        PanelHeader(
            gitChanges?.branch?.let { "On $it" } ?: directory ?: link.workspace,
            isPath = gitChanges?.branch == null,
        ) {
            IconButton(onClick = { reload++ }) { LoomIcon(LoomIcons.Refresh, "Refresh") }
        }
        if (session != null) {
            ChoiceChips(
                listOf(
                    Choice(gitChanges?.files?.size?.let { "Uncommitted $it" } ?: "Uncommitted", LoomIcons.GitCompare),
                    Choice(sessionChanges?.size?.let { "This session $it" } ?: "This session", LoomIcons.Bot),
                ),
                selected = tab,
                onSelect = { picked = it },
            )
        }
        val totals = if (tab == 0) {
            gitChanges?.files?.let { files ->
                ChangeTotals(files.size, files.sumOf { it.added }, files.sumOf { it.removed }, gitChanges.truncated)
            }
        } else {
            sessionChanges?.let { files -> ChangeTotals(files.size, files.sumOf { it.added }, files.sumOf { it.removed }) }
        }
        if (totals != null && totals.files > 0) ChangeSummary(totals)
        if (tab == 0) {
            LoadedContent(git, onRetry = { reload++ }) { changes ->
                val mine = sessionChanges.orEmpty().map { it.displayPath }.toSet()
                when {
                    !changes.repository -> CenteredMessage("The directory is not a git repository.")
                    changes.files.isEmpty() -> CenteredMessage("No uncommitted changes.")
                    else -> LazyColumn(Modifier.fillMaxSize()) {
                        changes.files.forEachIndexed { index, change ->
                            val repository = change.repository
                            if (repository != null && repository != changes.files.getOrNull(index - 1)?.repository) {
                                item(key = "repository/$repository") {
                                    Text(
                                        repository,
                                        style = MaterialTheme.typography.titleSmall,
                                        color = MaterialTheme.colorScheme.primary,
                                        modifier = Modifier.padding(start = LoomSpacing.edge, end = LoomSpacing.edge, top = 10.dp, bottom = 2.dp),
                                    )
                                }
                            }
                            item(key = change.path) {
                                ChangeRow(
                                    path = change.path,
                                    detail = change.oldPath?.let { "← $it" },
                                    kind = change.kind,
                                    added = change.added,
                                    removed = change.removed,
                                    binary = change.binary,
                                    bySession = change.path in mine,
                                ) {
                                    app.navigator.push(
                                        Screen.Diff(
                                            link.host,
                                            link.instance,
                                            change.path,
                                            change.oldPath,
                                            directory = directory,
                                        ),
                                    )
                                }
                                HorizontalDivider()
                            }
                        }
                        if (changes.truncated) {
                            item(key = "truncated") { Truncated("Showing the first ${changes.files.size} files.") }
                        }
                    }
                }
            }
        } else {
            LoadedContent(touched, onRetry = { reload++ }) { changes ->
                if (changes.isEmpty()) {
                    CenteredMessage("This session has not changed any files yet.")
                    return@LoadedContent
                }
                LazyColumn(Modifier.fillMaxSize()) {
                    items(changes, key = { it.path }) { change ->
                        ChangeRow(
                            path = change.displayPath,
                            detail = null,
                            kind = if (change.created) ChangeKind.ADDED else ChangeKind.MODIFIED,
                            added = change.added,
                            removed = change.removed,
                            binary = false,
                            bySession = false,
                        ) {
                            app.navigator.push(
                                Screen.Diff(link.host, link.instance, change.path, session = session),
                            )
                        }
                        HorizontalDivider()
                    }
                }
            }
        }
    }
}

data class ChangeTotals(val files: Int, val added: UInt, val removed: UInt, val truncated: Boolean = false) {
    fun label(): String {
        val count = if (truncated) "$files+" else "$files"
        return if (files == 1 && !truncated) "1 file" else "$count files"
    }
}

@Composable
fun ChangeSummary(totals: ChangeTotals) {
    Row(
        Modifier.fillMaxWidth().padding(horizontal = LoomSpacing.edge, vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(totals.label(), style = MaterialTheme.typography.labelLarge)
        LineCounts(totals.added, totals.removed)
    }
}

@Composable
private fun Truncated(text: String) {
    Text(
        text,
        style = MaterialTheme.typography.bodySmall,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = Modifier.padding(horizontal = LoomSpacing.edge, vertical = 12.dp),
    )
}

/** The icon of a kind of change, in its color. */
@Composable
private fun changeIcon(kind: ChangeKind): Pair<Int, Color> = when (kind) {
    ChangeKind.ADDED, ChangeKind.UNTRACKED -> LoomIcons.FilePlus to LoomColors.success
    ChangeKind.DELETED -> LoomIcons.FileMinus to MaterialTheme.colorScheme.error
    ChangeKind.RENAMED, ChangeKind.COPIED -> LoomIcons.FileSymlink to LoomColors.hunk
    ChangeKind.CONFLICTED -> LoomIcons.TriangleAlert to LoomColors.warning
    ChangeKind.MODIFIED, ChangeKind.TYPE_CHANGED -> LoomIcons.FilePen to MaterialTheme.colorScheme.onSurfaceVariant
}

private fun kindLabel(kind: ChangeKind): String = when (kind) {
    ChangeKind.MODIFIED -> "Modified"
    ChangeKind.ADDED -> "Added"
    ChangeKind.DELETED -> "Deleted"
    ChangeKind.RENAMED -> "Renamed"
    ChangeKind.COPIED -> "Copied"
    ChangeKind.TYPE_CHANGED -> "Type changed"
    ChangeKind.UNTRACKED -> "Untracked"
    ChangeKind.CONFLICTED -> "Conflicted"
}

/** Lines added and removed, as `+3 −1` in green and red. */
@Composable
fun LineCounts(added: UInt, removed: UInt) {
    val green = LoomColors.success
    val red = MaterialTheme.colorScheme.error
    Text(
        buildAnnotatedString {
            withStyle(SpanStyle(color = green)) { append("+$added") }
            append(" ")
            withStyle(SpanStyle(color = red)) { append("−$removed") }
        },
        style = MaterialTheme.typography.labelMedium,
        fontFamily = LoomFonts.code,
    )
}

@Composable
private fun ChangeRow(
    path: String,
    detail: String?,
    kind: ChangeKind,
    added: UInt,
    removed: UInt,
    binary: Boolean,
    bySession: Boolean,
    onOpen: () -> Unit,
) {
    val (icon, color) = changeIcon(kind)
    CompactListItem(
        modifier = Modifier.clickable(onClick = onOpen),
        leadingContent = { LoomIcon(icon, kindLabel(kind), size = 20.dp, tint = color) },
        headlineContent = {
            Text(path.substringAfterLast('/'), maxLines = 1, overflow = TextOverflow.MiddleEllipsis)
        },
        supportingContent = {
            val directory = path.substringBeforeLast('/', "")
            Text(
                listOfNotNull(directory.ifEmpty { null }, detail).joinToString("  "),
                maxLines = 1,
                overflow = TextOverflow.StartEllipsis,
            )
        },
        trailingContent = {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                modifier = Modifier.padding(end = 8.dp),
            ) {
                // The session changed this file too.
                if (bySession) {
                    LoomIcon(LoomIcons.Bot, "Changed by this session", size = 16.dp, tint = MaterialTheme.colorScheme.primary)
                }
                if (binary) {
                    Text("binary", style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                } else {
                    LineCounts(added, removed)
                }
            }
        },
    )
}

data class DiffTarget(val path: String, val oldPath: String?, val shownPath: String)

fun gitDiffTargets(changes: GitChanges): List<DiffTarget> =
    changes.files.map { DiffTarget(it.path, it.oldPath, it.path) }

fun sessionDiffTargets(changes: List<SessionChange>): List<DiffTarget> =
    changes.map { DiffTarget(it.path, null, it.displayPath) }

fun diffPages(listed: List<DiffTarget>?, path: String, oldPath: String?): Pair<List<DiffTarget>, Int> {
    val index = listed?.indexOfFirst { it.path == path } ?: -1
    return if (listed != null && index >= 0) {
        listed to index
    } else {
        listOf(DiffTarget(path, oldPath, path)) to 0
    }
}

/**
 * A file's diff, as the session changed it or as it differs from git's last
 * commit. Swipe to the other files of the same list.
 */
@Composable
fun DiffScreen(
    app: LoomApplication,
    link: AgentLink,
    path: String,
    oldPath: String?,
    session: String?,
    directory: String? = null,
) {
    val snackbar = remember { SnackbarHostState() }
    val scope = rememberCoroutineScope()
    var reload by remember { mutableIntStateOf(0) }
    val listed = rememberLoaded(link, reload, session, directory) {
        if (session != null) {
            sessionDiffTargets(link.connection().sessionChanges(session))
        } else {
            gitDiffTargets(link.connection().gitChanges(directory))
        }
    }
    val (pages, start) = diffPages((listed as? Loaded.Ready)?.value, path, oldPath)
    val loading = listed is Loaded.Loading
    val pager = key(loading) { rememberPagerState(initialPage = start) { pages.size } }
    val current = pages.getOrNull(pager.currentPage) ?: pages.first()
    val shown = current.shownPath

    Scaffold(
        topBar = {
            LoomTopBar(
                shown.substringAfterLast('/'),
                subtitle = shown.substringBeforeLast('/', "").ifEmpty { null }
                    ?.let { if (session != null) "Changed by this session: $it" else it }
                    ?: if (session != null) "Changed by this session" else null,
                subtitleIsPath = true,
                onBack = { app.navigator.pop() },
            ) {
                WrapButton(app)
                IconButton(onClick = { reload++ }) { LoomIcon(LoomIcons.Refresh, "Reload") }
            }
        },
        bottomBar = {
            if (pages.size > 1) {
                DiffNavigator(
                    page = pager.currentPage,
                    count = pages.size,
                    onPage = { scope.launch { pager.animateScrollToPage(it) } },
                )
            }
        },
        snackbarHost = { LoomSnackbarHost(snackbar) },
    ) { padding ->
        Column(Modifier.fillMaxSize().padding(padding)) {
            LinkBanner(link.state, onRetry = link::retryNow)
            if (loading) {
                LoadedContent(listed, onRetry = { reload++ }) {}
            } else {
                HorizontalPager(
                    pager,
                    modifier = Modifier.fillMaxSize(),
                    key = { pages[it].path },
                    beyondViewportPageCount = 0,
                ) { index ->
                    DiffPage(app, link, pages[index], session, directory, reload, onRetry = { reload++ })
                }
            }
        }
    }
}

@Composable
private fun DiffPage(
    app: LoomApplication,
    link: AgentLink,
    target: DiffTarget,
    session: String?,
    directory: String?,
    reload: Int,
    onRetry: () -> Unit,
) {
    val diff = rememberLoaded(link, reload, target.path, target.oldPath, session, directory) {
        if (session != null) {
            link.connection().sessionDiff(session, target.path)
        } else {
            link.connection().gitDiff(directory, target.path, target.oldPath)
        }
    }
    Column(Modifier.fillMaxSize()) {
        LoadedContent(diff, onRetry = onRetry) { view ->
            Row(
                Modifier.fillMaxWidth().padding(horizontal = LoomSpacing.edge, vertical = 2.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                LineCounts(view.added, view.removed)
                val notes = listOfNotNull(
                    view.language,
                    "only its start; the diff is too long".takeIf { view.truncated },
                )
                Text(
                    notes.joinToString(" · "),
                    style = MaterialTheme.typography.bodySmall,
                    color = if (view.truncated) LoomColors.warning else MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            when {
                view.binary -> CenteredMessage("This is a binary file, which Loom does not diff.")
                view.rows.isEmpty() -> CenteredMessage("No differences.")
                else -> DiffRows(app, view)
            }
        }
    }
}

@Composable
fun DiffNavigator(page: Int, count: Int, onPage: (Int) -> Unit) {
    Surface(color = MaterialTheme.colorScheme.surfaceContainer) {
        Row(
            Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 8.dp, vertical = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            IconAction(LoomIcons.ChevronLeft, "Previous file", { onPage(page - 1) }, enabled = page > 0, size = 48.dp)
            Text(
                "File ${page + 1} of $count",
                style = MaterialTheme.typography.labelLarge,
                textAlign = TextAlign.Center,
                modifier = Modifier.weight(1f),
            )
            IconAction(LoomIcons.ChevronRight, "Next file", { onPage(page + 1) }, enabled = page < count - 1, size = 48.dp)
        }
    }
}

@Composable
private fun DiffRows(app: LoomApplication, view: DiffView) {
    val colors = SyntaxColors.current
    val added = LoomColors.success
    val removed = MaterialTheme.colorScheme.error
    val hunk = LoomColors.hunk
    val muted = MaterialTheme.colorScheme.onSurfaceVariant
    val hunkBackground = MaterialTheme.colorScheme.surfaceContainerHigh
    val digits = remember(view) {
        (view.rows.maxOfOrNull { maxOf(it.old ?: 0u, it.new ?: 0u) } ?: 0u).toString().length
    }
    val widest = remember(view) { view.rows.maxOfOrNull { columns(it.text) } ?: 0 }
    CodeList(
        count = view.rows.size,
        widest = widest + 2,
        gutterColumns = digits * 2,
        wrap = app.settings.wrapCode,
        content = Triple(view, colors, added),
        modifier = Modifier.fillMaxSize(),
        background = { index ->
            when (view.rows[index].kind) {
                DiffKind.ADDED -> added.copy(alpha = 0.14f)
                DiffKind.REMOVED -> removed.copy(alpha = 0.14f)
                DiffKind.HUNK -> hunkBackground
                DiffKind.CONTEXT, DiffKind.NOTE -> null
            }
        },
        gutter = { index ->
            val row = view.rows[index]
            Row {
                LineNumber(row.old?.toInt(), digits)
                LineNumber(row.new?.toInt(), digits)
            }
        },
    ) { index ->
        val row = view.rows[index]
        when (row.kind) {
            DiffKind.HUNK -> buildAnnotatedString { withStyle(SpanStyle(color = hunk)) { append(row.text) } }
            DiffKind.NOTE -> buildAnnotatedString { withStyle(SpanStyle(color = muted)) { append(row.text) } }
            else -> buildAnnotatedString {
                val sign = when (row.kind) {
                    DiffKind.ADDED -> "+ "
                    DiffKind.REMOVED -> "- "
                    else -> "  "
                }
                withStyle(SpanStyle(color = if (row.kind == DiffKind.ADDED) added else if (row.kind == DiffKind.REMOVED) removed else muted)) {
                    append(sign)
                }
                append(highlighted(row.text, row.spans, colors))
            }
        }
    }
}
