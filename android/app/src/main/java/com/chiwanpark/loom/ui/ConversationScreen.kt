package com.chiwanpark.loom.ui

import android.content.ClipData
import android.content.ClipboardManager
import android.graphics.BitmapFactory
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.animateContentSize
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.IconButton
import androidx.compose.material3.LocalMinimumInteractiveComponentSize
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import com.chiwanpark.loom.AgentLink
import com.chiwanpark.loom.ConversationState
import com.chiwanpark.loom.LinkState
import com.chiwanpark.loom.LoomApplication
import com.chiwanpark.loom.ShownItem
import com.chiwanpark.loom.core.Activity
import com.chiwanpark.loom.core.Delivery
import com.chiwanpark.loom.core.ConversationItem
import com.chiwanpark.loom.core.ImageData
import com.chiwanpark.loom.core.JobSummary
import com.chiwanpark.loom.core.JobsStop
import com.chiwanpark.loom.core.NoticeLevel
import com.chiwanpark.loom.core.SessionStatus
import com.chiwanpark.loom.core.SlashInvocation
import com.chiwanpark.loom.core.SlashParse
import com.chiwanpark.loom.core.ToolArguments
import com.chiwanpark.loom.core.ToolState
import com.chiwanpark.loom.core.jobsWarning
import com.chiwanpark.loom.core.parseSlash
import com.chiwanpark.loom.core.slashSuggestions
import com.chiwanpark.loom.ui.components.ButtonSize
import com.chiwanpark.loom.ui.components.ButtonStyle
import com.chiwanpark.loom.ui.components.LoomButton
import com.chiwanpark.loom.userMessage
import com.mikepenz.markdown.compose.LocalMarkdownColors
import com.mikepenz.markdown.compose.LocalMarkdownDimens
import com.mikepenz.markdown.compose.LocalMarkdownPadding
import com.mikepenz.markdown.compose.components.MarkdownComponents
import com.mikepenz.markdown.compose.components.markdownComponents
import com.mikepenz.markdown.compose.elements.MarkdownCodeBackground
import com.mikepenz.markdown.compose.elements.MarkdownCodeBlock
import com.mikepenz.markdown.compose.elements.MarkdownCodeFence
import com.mikepenz.markdown.compose.elements.MarkdownTable
import com.mikepenz.markdown.compose.elements.MarkdownTableHeader
import com.mikepenz.markdown.compose.elements.MarkdownTableRow
import com.mikepenz.markdown.m3.Markdown
import com.mikepenz.markdown.m3.markdownTypography
import com.mikepenz.markdown.model.MarkdownTypography
import com.mikepenz.markdown.model.rememberMarkdownState
import java.io.IOException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.intellij.markdown.ast.getTextInNode

/**
 * A session's conversation: what the agent does, and what the user asks of it.
 * It is the content of a session tab; the codespace screen has its top bar.
 */
@Composable
fun ConversationScreen(
    app: LoomApplication,
    link: AgentLink,
    session: String,
    snackbar: SnackbarHostState,
    onShowJob: (ULong) -> Unit = {},
    onNewSession: () -> Unit = {},
    onNewSessionIn: (String) -> Unit = {},
    onChangeDirectory: () -> Unit = {},
    onResume: () -> Unit = {},
    onArchive: () -> Unit = {},
    onRename: () -> Unit = {},
    onSystemPrompt: () -> Unit = {},
) {
    val conversation = link.conversation(session)
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    var setting by remember { mutableStateOf<SessionSetting?>(null) }
    var rewinding by remember { mutableStateOf<Long?>(null) }
    var clearing by remember { mutableStateOf(false) }
    var showing by remember { mutableStateOf<Long?>(null) }
    var draft by rememberSaveable { mutableStateOf("") }
    val images = conversation.draftImages
    val pickImages = rememberLauncherForActivityResult(
        ActivityResultContracts.PickMultipleVisualMedia(MAX_DRAFT_IMAGES),
    ) { uris ->
        scope.attempt(snackbar) {
            for (uri in uris.take(MAX_DRAFT_IMAGES - images.size)) {
                val image = loadDraftImage(context, uri)
                if (images.sumOf { it.image.data.size } + image.image.data.size > MAX_PROMPT_IMAGE_BYTES) {
                    throw IOException("The images of a message must be 12 MiB or less in total")
                }
                images.add(image)
            }
        }
    }

    // Follows the conversation while it is on the back stack, also after reconnecting
    // and after the agent was restarted, when the link may be another one.
    val connected = link.state == LinkState.Connected
    LaunchedEffect(link, connected) {
        if (connected) {
            try {
                link.openSession(session)
            } catch (e: Exception) {
                if (e is kotlinx.coroutines.CancellationException) throw e
                snackbar.showSnackbar(e.userMessage())
            }
        }
    }
    DisposableEffect(session) {
        onDispose {
            val stillThere = app.navigator.follows(link.host, link.instance)
            if (!stillThere) app.scope.launch { link.closeSession(session) }
        }
    }
    // Its notification has been seen, also when the app comes back on screen with it.
    val foreground by app.foreground.collectAsState()
    LaunchedEffect(link.host, session, foreground) {
        if (foreground) app.push.clear(link.host, session)
    }
    // A session on screen has been seen: the agent makes it idle when it is completed,
    // and takes down its notifications on the other devices.
    val completed = conversation.status == SessionStatus.COMPLETED
    LaunchedEffect(link, session, connected, foreground, completed) {
        if (connected && foreground) {
            try {
                link.connection().markSeen(session)
            } catch (e: Exception) {
                if (e is kotlinx.coroutines.CancellationException) throw e
            }
        }
    }

    val waitingApprovals by remember(conversation) { derivedStateOf { waitingApprovals(conversation.items) } }
    val busy = conversation.status != SessionStatus.IDLE && !completed

    fun command(invocation: SlashInvocation) {
        val connection = { link.connection() }
        when (invocation) {
            is SlashInvocation.Compact -> scope.attempt(snackbar) {
                connection().compactSession(session, invocation.focus)
            }
            SlashInvocation.Clear -> if (link.runningJobs(session) > 0) {
                clearing = true
            } else {
                scope.attempt(snackbar) { connection().clearSession(session) }
            }
            SlashInvocation.Continue -> scope.attempt(snackbar) { connection().continueSession(session) }
            SlashInvocation.Model -> setting = SessionSetting.Model
            is SlashInvocation.Effort -> invocation.effort?.let { effort ->
                scope.attempt(snackbar) { connection().setReasoning(session, effort) }
            } ?: run { setting = SessionSetting.Reasoning }
            is SlashInvocation.Policy -> invocation.policy?.let { policy ->
                scope.attempt(snackbar) { connection().setPolicy(session, policy) }
            } ?: run { setting = SessionSetting.Policy }
            is SlashInvocation.CommentGuard -> invocation.enabled?.let { enabled ->
                scope.attempt(snackbar) { connection().setCommentGuard(session, enabled) }
            } ?: run { setting = SessionSetting.CommentGuard }
            is SlashInvocation.Rename -> invocation.title?.let { title ->
                scope.attempt(snackbar) { connection().renameSession(session, title) }
            } ?: onRename()
            is SlashInvocation.New -> invocation.directory?.let(onNewSessionIn) ?: onNewSession()
            is SlashInvocation.Cd -> invocation.directory?.let { directory ->
                scope.attempt(snackbar) {
                    val moved = connection().setSessionDirectory(session, directory)
                    snackbar.showSnackbar("The session works in ${moved.directory} now.")
                }
            } ?: onChangeDirectory()
            SlashInvocation.Resume -> onResume()
            SlashInvocation.Archive -> onArchive()
            SlashInvocation.Unarchive -> scope.attempt(snackbar) { connection().archiveSession(session, false) }
            SlashInvocation.SystemPrompt -> onSystemPrompt()
            SlashInvocation.Help -> draft = "/"
        }
    }

    fun runSlash(invocation: SlashInvocation, unavailable: String?) {
        if (unavailable != null) {
            scope.launch { snackbar.showSnackbar(unavailable) }
            return
        }
        draft = ""
        command(invocation)
    }

    fun sendMessage(chosen: Delivery) {
        val text = draft
        val sent = images.toList()
        draft = ""
        images.clear()
        scope.launch {
            try {
                link.connection().sendPrompt(session, text, sent.map { it.image }, chosen)
            } catch (e: Exception) {
                if (e is kotlinx.coroutines.CancellationException) throw e
                if (draft.isEmpty()) draft = text
                if (images.isEmpty()) images.addAll(sent)
                snackbar.showSnackbar(e.userMessage())
            }
        }
    }

    val suggestions = remember(draft, conversation.slash, connected) {
        if (connected) slashSuggestions(draft, conversation.slash) else emptyList()
    }

    Column(Modifier.fillMaxSize()) {
        Box(Modifier.weight(1f).fillMaxWidth()) {
            if (!conversation.loaded) {
                ConversationSkeleton()
            } else {
                Messages(
                    conversation,
                    onLoadEarlier = { app.scope.launch { link.loadEarlier(session) } },
                    onRewind = { key -> rewinding = key },
                    jobs = link.jobs,
                    onShowJob = onShowJob,
                    showing = showing,
                    onShown = { showing = null },
                )
            }
        }
        ApprovalCard(
            waitingApprovals,
            enabled = connected,
            onDecide = { callId, decision ->
                scope.attempt(snackbar) { link.connection().resolveApproval(session, callId, decision) }
            },
            onShow = { key -> showing = key },
        )
        WaitingMessages(conversation.waiting, enabled = connected, onTakeBack = { id ->
            scope.attempt(snackbar) {
                val taken = link.connection().takeBack(session, id)
                draft = listOf(draft.trimEnd(), taken.text).filter { it.isNotEmpty() }.joinToString("\n\n")
            }
        })
        Composer(
            text = draft,
            onTextChange = { draft = it },
            images = images,
            onAttach = {
                pickImages.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly))
            },
            onRemoveImage = { images.remove(it) },
            busy = busy,
            enabled = connected,
            suggestions = suggestions,
            onRunSuggestion = { suggestion ->
                val parsed = parseSlash(suggestion.completion.trimEnd(), conversation.slash)
                if (parsed is SlashParse.Command) runSlash(parsed.invocation, parsed.unavailable)
            },
            onCompleteSuggestion = { suggestion ->
                draft = suggestion.completion
            },
            controls = {
                SessionControls(
                    model = conversation.model,
                    reasoning = conversation.reasoning,
                    policy = conversation.policy,
                    commentGuard = conversation.commentGuard,
                    contextTokens = conversation.contextTokens,
                    contextWindow = conversation.contextWindow,
                    enabled = connected,
                    onModel = { setting = SessionSetting.Model },
                    onPolicy = { setting = SessionSetting.Policy },
                    onCommentGuard = { setting = SessionSetting.CommentGuard },
                )
            },
            onSend = { chosen ->
                when (val parsed = parseSlash(draft, conversation.slash)) {
                    is SlashParse.Message -> sendMessage(chosen)
                    is SlashParse.Command -> runSlash(parsed.invocation, parsed.unavailable)
                    is SlashParse.Invalid -> {
                        scope.launch { snackbar.showSnackbar(parsed.message) }
                    }
                }
            },
            onStop = { scope.attempt(snackbar) { link.connection().interrupt(session) } },
        )
    }

    setting?.let { shown ->
        SessionSettingSheet(
            link,
            setting = shown,
            model = conversation.model,
            reasoning = conversation.reasoning,
            policy = conversation.policy,
            commentGuard = conversation.commentGuard,
            onModel = { model -> scope.attempt(snackbar) { link.connection().setModel(session, model) } },
            onReasoning = { reasoning -> scope.attempt(snackbar) { link.connection().setReasoning(session, reasoning) } },
            onPolicy = { policy -> scope.attempt(snackbar) { link.connection().setPolicy(session, policy) } },
            onCommentGuard = { on -> scope.attempt(snackbar) { link.connection().setCommentGuard(session, on) } },
            onDismiss = { setting = null },
        )
    }
    if (clearing) {
        val warning = jobsWarning(link.runningJobs(session).toUInt(), JobsStop.CLEAR_SESSION)
        ConfirmDialog(
            title = "Clear the conversation?",
            text = listOfNotNull(
                warning,
                "The agent forgets the conversation. The session's tasks and the notes stay.",
            ).joinToString(" "),
            confirm = "Clear",
            onConfirm = { scope.attempt(snackbar) { link.connection().clearSession(session) } },
            onDismiss = { clearing = false },
        )
    }
    rewinding?.let { key ->
        ConfirmDialog(
            title = "Rewind to before this message?",
            text = "The agent forgets this message and everything after it. " +
                "The message goes back into the prompt box, so you can edit it and send it again. " +
                "Files in the workspace stay as they are now: the agent does not undo its changes.",
            confirm = "Rewind",
            onConfirm = {
                scope.attempt(snackbar) {
                    val taken = link.connection().rewindSession(session, key.toULong())
                    draft = listOf(draft.trimEnd(), taken.text).filter { it.isNotEmpty() }.joinToString("\n\n")
                }
            },
            onDismiss = { rewinding = null },
        )
    }
}

@Composable
internal fun ConversationSkeleton() {
    val alpha = if (rememberReduceMotion()) {
        1f
    } else {
        val value by rememberInfiniteTransition(label = "skeleton").animateFloat(
            initialValue = 1f,
            targetValue = 0.5f,
            animationSpec = infiniteRepeatable(tween(900), RepeatMode.Reverse),
            label = "alpha",
        )
        value
    }
    val color = MaterialTheme.colorScheme.surfaceContainerHigh
    @Composable
    fun Bar(width: Float, height: Dp, shape: Shape = LoomShapes.medium) {
        Box(Modifier.fillMaxWidth(width).height(height).background(color, shape))
    }
    Column(
        Modifier
            .fillMaxSize()
            .padding(horizontal = LoomSpacing.chatEdge, vertical = 16.dp)
            .graphicsLayer { this.alpha = alpha }
            .semantics { contentDescription = "Loading the conversation" },
        verticalArrangement = Arrangement.spacedBy(10.dp, Alignment.Bottom),
        horizontalAlignment = Alignment.End,
    ) {
        Bar(0.62f, 44.dp, LoomShapes.large)
        Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Bar(0.92f, 14.dp, LoomShapes.pill)
            Bar(0.78f, 14.dp, LoomShapes.pill)
            Bar(1f, 36.dp)
            Bar(0.55f, 14.dp, LoomShapes.pill)
        }
        Bar(0.48f, 44.dp, LoomShapes.large)
    }
}

/**
 * The conversation, newest at the bottom. It follows new messages while the
 * reader is at the bottom, and stays put once they scroll up to read.
 */
@Composable
internal fun Messages(
    conversation: ConversationState,
    onLoadEarlier: () -> Unit,
    onRewind: (Long) -> Unit,
    jobs: List<JobSummary>,
    onShowJob: (ULong) -> Unit,
    showing: Long?,
    onShown: () -> Unit,
) {
    val items = conversation.items
    val rows by remember(conversation) { derivedStateOf { conversationRows(conversation.items.toList()) } }
    val listState = rememberLazyListState()
    val scope = rememberCoroutineScope()
    // Only the latest items are loaded; earlier ones come when the reader nears the top.
    LaunchedEffect(listState) {
        // Also after a page lands, in case the top is still in view.
        snapshotFlow {
            val info = listState.layoutInfo
            val nearTop = info.totalItemsCount > 0 &&
                (info.visibleItemsInfo.lastOrNull()?.index ?: 0) >= info.totalItemsCount - 3
            Triple(nearTop, conversation.items.size, conversation.loadingEarlier)
        }
            .filter { (nearTop, _, loading) -> nearTop && !loading }
            .collect { if (conversation.hasOlder) onLoadEarlier() }
    }
    // Whether to keep the newest message in view; only the reader's own scrolling changes it.
    var follow by remember { mutableStateOf(true) }
    var seenRows by remember { mutableStateOf(0) }
    LaunchedEffect(listState) {
        snapshotFlow { listState.isScrollInProgress }
            .filter { !it }
            .collect {
                val bottom = listState.firstVisibleItemIndex == 0 && listState.firstVisibleItemScrollOffset < 64
                if (follow && !bottom) seenRows = rows.size
                follow = bottom
            }
    }
    LaunchedEffect(conversation.revision, conversation.activity) {
        if (follow) listState.scrollToItem(0)
    }
    val hasActivity = statusRow(conversation) != null
    LaunchedEffect(showing) {
        val key = showing ?: return@LaunchedEffect
        val row = rows.indexOfFirst { row ->
            row.key == key || (row is ConversationRow.Tools && row.tools.any { it.key == key })
        }
        if (row >= 0) {
            follow = false
            seenRows = rows.size
            listState.animateScrollToItem((if (hasActivity) 1 else 0) + rows.size - 1 - row)
        }
        onShown()
    }
    Box(Modifier.fillMaxSize()) {
        // Reversed, so the newest item sits at the bottom and grows upward.
        LazyColumn(
            state = listState,
            reverseLayout = true,
            modifier = Modifier.fillMaxSize(),
            contentPadding = androidx.compose.foundation.layout.PaddingValues(horizontal = LoomSpacing.chatEdge, vertical = 6.dp),
            verticalArrangement = Arrangement.Bottom,
        ) {
            statusRow(conversation)?.let { row ->
                item(key = "activity") {
                    Box(Modifier.padding(top = if (items.isEmpty()) 0.dp else 6.dp)) { row() }
                }
            }
            // Keyed by item, so items that load above keep the ones in view in place.
            items(
                count = rows.size,
                key = { rows[rows.size - 1 - it].let { row -> if (row is ConversationRow.Tools) "g${row.key}" else row.key } },
                contentType = { rows[rows.size - 1 - it].let { row -> if (row is ConversationRow.Tools) 0 else 1 } },
            ) { reversed ->
                val index = rows.size - 1 - reversed
                val row = rows[index]
                val previous = when (val before = rows.getOrNull(index - 1)) {
                    is ConversationRow.Single -> before.shown.item
                    is ConversationRow.Tools -> before.tools.last().item
                    null -> null
                }
                val idle = conversation.status == SessionStatus.IDLE || conversation.status == SessionStatus.COMPLETED
                when (row) {
                    is ConversationRow.Tools -> Box(Modifier.padding(top = gapBefore(previous, row.tools.first().item))) {
                        ToolGroup(row.tools, jobs, onShowJob)
                    }
                    is ConversationRow.Single -> {
                        val item = row.shown.item
                        val key = row.shown.key
                        Box(Modifier.padding(top = gapBefore(previous, item))) {
                            when (item) {
                                is ConversationItem.User -> UserMessage(
                                    item,
                                    rewind = if (idle && key >= conversation.rewindFrom) ({ onRewind(key) }) else null,
                                )
                                is ConversationItem.Assistant -> AssistantMessage(item)
                                is ConversationItem.Tool -> ToolCall(
                                    item,
                                    job = item.job?.let { id -> id to jobs.firstOrNull { it.id == id } },
                                    onShowJob = onShowJob,
                                )
                                is ConversationItem.Notice -> Notice(item)
                            }
                        }
                    }
                }
            }
            item(key = "start") { SessionStart(conversation, onLoadEarlier) }
        }
        if (!follow) {
            val unseen = (rows.size - seenRows).coerceAtLeast(0)
            LoomButton(
                if (unseen > 0) "$unseen new" else "Latest",
                onClick = {
                    follow = true
                    scope.launch { listState.scrollToItem(0) }
                },
                icon = LoomIcons.ArrowDown,
                style = if (unseen > 0) ButtonStyle.Accent else ButtonStyle.Tonal,
                size = ButtonSize.Small,
                modifier = Modifier.align(Alignment.BottomCenter).padding(12.dp).shadow(3.dp, LoomShapes.pill),
            )
        }
    }
}

/** The top of the list: earlier items loading, a way to load them, or the start of the session. */
@Composable
private fun SessionStart(conversation: ConversationState, onLoadEarlier: () -> Unit) {
    Box(Modifier.fillMaxWidth().padding(vertical = 4.dp), contentAlignment = Alignment.Center) {
        when {
            conversation.loadingEarlier -> CircularProgressIndicator(Modifier.size(24.dp), strokeWidth = 2.dp)
            conversation.hasOlder -> IconButton(onClick = onLoadEarlier) {
                LoomIcon(
                    LoomIcons.ChevronsUp,
                    "Load earlier messages",
                    size = 20.dp,
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            else -> Text(
                "Beginning of the session",
                style = MaterialTheme.typography.labelMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

/**
 * The space above an item, as on the desktop: little between tool calls, so
 * a run of them reads as one block, and the most above a prompt, where a
 * turn starts.
 */
private fun gapBefore(previous: ConversationItem?, item: ConversationItem): Dp = when {
    previous == null -> 0.dp
    item is ConversationItem.User -> 16.dp
    previous is ConversationItem.Tool && item is ConversationItem.Tool -> 3.dp
    else -> 8.dp
}

/**
 * The row under the items while the session does something no item shows:
 * the model thinking before any reasoning streams in, or writing tool calls.
 * Running tools, approvals, and answers show on their own blocks.
 */
private fun statusRow(conversation: ConversationState): (@Composable () -> Unit)? =
    when (conversation.activity) {
        is Activity.Thinking -> if (reasoningStreams(conversation)) null else ({ ActivityRow("Thinking") })
        is Activity.Responding -> if (answerStreams(conversation)) null else ({ ActivityRow("Responding") })
        else -> null
    }

/** Whether the reasoning of the answer being written streams in, so its block says the model thinks. */
private fun reasoningStreams(conversation: ConversationState): Boolean {
    val last = conversation.items.lastOrNull()?.item
    return last is ConversationItem.Assistant && last.streaming && last.reasoning.isNotEmpty()
}

/** Whether the text of the answer being written streams in, so the answer shows that the model responds. */
private fun answerStreams(conversation: ConversationState): Boolean {
    val last = conversation.items.lastOrNull()?.item
    return last is ConversationItem.Assistant && last.streaming && last.text.isNotEmpty()
}

@Composable
private fun ActivityRow(label: String) {
    Row(
        Modifier.fillMaxWidth().padding(horizontal = LoomSpacing.inset, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        WorkingDots()
        Text(
            label,
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

@Composable
fun WorkingDots(color: Color = LoomColors.accent) {
    if (rememberReduceMotion()) {
        StillDots(color)
        return
    }
    val transition = rememberInfiniteTransition(label = "dots")
    val phase by transition.animateFloat(
        initialValue = 0f,
        targetValue = 3f,
        animationSpec = infiniteRepeatable(tween(1200, easing = LinearEasing), RepeatMode.Restart),
        label = "phase",
    )
    Row(
        Modifier.clearAndSetSemantics {},
        horizontalArrangement = Arrangement.spacedBy(4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        repeat(3) { dot ->
            val distance = ((phase - dot + 3f) % 3f).let { if (it > 1.5f) 3f - it else it }
            val lift = (1f - distance).coerceIn(0f, 1f)
            Box(
                Modifier
                    .size(6.dp)
                    .graphicsLayer {
                        alpha = 0.35f + 0.65f * lift
                        translationY = -3.dp.toPx() * lift
                    }
                    .background(color, CircleShape),
            )
        }
    }
}

@Composable
private fun StillDots(color: Color) {
    Row(
        Modifier.clearAndSetSemantics {},
        horizontalArrangement = Arrangement.spacedBy(4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        repeat(3) { dot ->
            Box(Modifier.size(6.dp).graphicsLayer { alpha = 1f - 0.25f * dot }.background(color, CircleShape))
        }
    }
}

/**
 * The frame of every block that is not text: tool calls, the reasoning of an
 * answer, and the status row. A header row opens and closes the body.
 */
@Composable
private fun Block(
    border: Color? = null,
    color: Color = MaterialTheme.colorScheme.surfaceContainerLow,
    expanded: Boolean = false,
    onToggle: (() -> Unit)? = null,
    header: @Composable RowScope.() -> Unit,
    body: (@Composable ColumnScope.() -> Unit)? = null,
) {
    Surface(
        modifier = Modifier.fillMaxWidth(),
        shape = LoomShapes.medium,
        border = border?.let { BorderStroke(1.dp, it) },
        color = color,
    ) {
        BlockContent(expanded, onToggle, header, body)
    }
}

@Composable
private fun BlockContent(
    expanded: Boolean,
    onToggle: (() -> Unit)?,
    header: @Composable RowScope.() -> Unit,
    body: (@Composable ColumnScope.() -> Unit)?,
) {
    Column(Modifier.animateContentSize()) {
        Row(
            Modifier
                .fillMaxWidth()
                .then(if (onToggle != null) Modifier.clickable(onClick = onToggle) else Modifier)
                .heightIn(min = 36.dp)
                .padding(horizontal = LoomSpacing.inset, vertical = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            header()
            if (onToggle != null) {
                LoomIcon(
                    LoomIcons.ChevronRight,
                    if (expanded) "Collapse" else "Expand",
                    Modifier.rotate(if (expanded) 90f else 0f),
                    size = 16.dp,
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
        if (body != null) {
            Column(
                Modifier.fillMaxWidth().padding(start = 8.dp, end = 8.dp, bottom = 8.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) { body() }
        }
    }
}

/** The header of a reasoning block: the brain, and a label that pulses while the model thinks. */
@Composable
private fun RowScope.ReasoningHeader(label: String, busy: Boolean) {
    LoomIcon(LoomIcons.Brain, null, size = 16.dp, tint = MaterialTheme.colorScheme.onSurfaceVariant)
    Text(
        label,
        style = MaterialTheme.typography.bodyMedium,
        color = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = if (busy) pulse() else 1f),
        modifier = Modifier.weight(1f),
    )
}

/** An alpha that fades in and out, for the label of work in progress. */
@Composable
private fun pulse(): Float {
    if (rememberReduceMotion()) return 1f
    val alpha by rememberInfiniteTransition(label = "pulse").animateFloat(
        initialValue = 1f,
        targetValue = 0.35f,
        animationSpec = infiniteRepeatable(tween(900), RepeatMode.Reverse),
        label = "alpha",
    )
    return alpha
}

/** A prompt of the user. A long press opens its menu: copy it, or rewind the conversation to before it, when [rewind] is set. */
@Composable
private fun UserMessage(item: ConversationItem.User, rewind: (() -> Unit)?) {
    val context = LocalContext.current
    var menu by remember { mutableStateOf(false) }
    Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.CenterEnd) {
        val shape = RoundedCornerShape(topStart = 18.dp, topEnd = 18.dp, bottomEnd = 6.dp, bottomStart = 18.dp)
        Surface(
            color = MaterialTheme.colorScheme.primaryContainer,
            shape = shape,
            modifier = Modifier
                .padding(start = 40.dp)
                .widthIn(max = 420.dp)
                .clip(shape)
                .combinedClickable(onClick = {}, onLongClick = { menu = true }),
        ) {
            Column(Modifier.padding(horizontal = 14.dp, vertical = 9.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                if (item.images.isNotEmpty()) {
                    Row(
                        Modifier.horizontalScroll(rememberScrollState()),
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        item.images.forEachIndexed { index, image ->
                            MessageImage(image, "Image ${index + 1}")
                        }
                    }
                }
                if (item.text.isNotEmpty()) Text(item.text)
            }
        }
        DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
            val close = { menu = false }
            if (item.text.isNotEmpty()) {
                MenuEntry("Copy", LoomIcons.Copy, close) {
                    context.getSystemService(ClipboardManager::class.java)
                        ?.setPrimaryClip(ClipData.newPlainText("Message", item.text))
                }
            }
            DropdownMenuItem(
                text = { Text("Rewind to here") },
                leadingIcon = { LoomIcon(LoomIcons.Undo, null, size = 18.dp) },
                enabled = rewind != null,
                onClick = {
                    close()
                    rewind?.invoke()
                },
            )
        }
    }
}

@Composable
private fun MessageImage(image: ImageData, description: String) {
    val bitmap by produceState<ImageBitmap?>(null, image) {
        value = withContext(Dispatchers.Default) {
            runCatching {
                val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
                BitmapFactory.decodeByteArray(image.data, 0, image.data.size, bounds)
                var sample = 1
                while (maxOf(bounds.outWidth, bounds.outHeight) / (sample * 2) >= 192) sample *= 2
                BitmapFactory.decodeByteArray(
                    image.data,
                    0,
                    image.data.size,
                    BitmapFactory.Options().apply { inSampleSize = sample },
                )?.asImageBitmap()
            }.getOrNull()
        }
    }
    val shape = LoomShapes.medium
    Box(Modifier.size(72.dp).clip(shape).background(MaterialTheme.colorScheme.surfaceContainerHighest)) {
        bitmap?.let {
            Image(it, description, contentScale = ContentScale.Crop, modifier = Modifier.fillMaxSize())
        } ?: LoomIcon(
            LoomIcons.Image,
            description,
            Modifier.align(Alignment.Center),
            size = 20.dp,
            tint = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

@Composable
private fun AssistantMessage(item: ConversationItem.Assistant) {
    var showReasoning by remember { mutableStateOf(false) }
    val thinking = item.streaming && item.text.isEmpty()
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        if (item.reasoning.isNotBlank()) {
            Block(
                expanded = showReasoning,
                onToggle = { showReasoning = !showReasoning },
                header = { ReasoningHeader(if (thinking) "Thinking…" else "Reasoning", busy = thinking) },
                body = if (showReasoning) {
                    {
                        SelectionContainer {
                            Text(
                                item.reasoning,
                                style = blockStyle(MaterialTheme.typography.bodySmall),
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    }
                } else {
                    null
                },
            )
        }
        if (item.text.isNotEmpty()) {
            SelectionContainer {
                val markdown = rememberMarkdownState(item.text, retainState = true)
                Markdown(
                    markdownState = markdown,
                    typography = answerTypography(),
                    components = answerComponents,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        }
    }
}

/** Code blocks with their language and a copy button, and tables with a copy button. */
private val answerComponents: MarkdownComponents = markdownComponents(
    codeFence = { model ->
        MarkdownCodeFence(model.content, model.node, style = model.typography.code) { code, language, style ->
            if (isMermaidDiagram(model.content, model.node)) {
                MermaidDiagram(code) { AnswerCode(code, language, style) }
            } else {
                AnswerCode(code, language, style)
            }
        }
    },
    codeBlock = { model ->
        MarkdownCodeBlock(model.content, model.node, style = model.typography.code) { code, language, style ->
            AnswerCode(code, language, style)
        }
    },
    table = { model ->
        Column(Modifier.fillMaxWidth()) {
            MarkdownTable(
                model.content,
                model.node,
                style = model.typography.table,
                headerBlock = { content, header, tableWidth, style ->
                    MarkdownTableHeader(
                        content = content,
                        header = header,
                        tableWidth = tableWidth,
                        style = style,
                        verticalAlignment = Alignment.Top,
                        maxLines = Int.MAX_VALUE,
                        overflow = TextOverflow.Clip,
                    )
                },
                rowBlock = { content, row, tableWidth, style ->
                    MarkdownTableRow(
                        content = content,
                        header = row,
                        tableWidth = tableWidth,
                        style = style,
                        verticalAlignment = Alignment.Top,
                        maxLines = Int.MAX_VALUE,
                        overflow = TextOverflow.Clip,
                    )
                },
            )
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
                CopyButton(model.node.getTextInNode(model.content).toString(), "Copy table")
            }
        }
    },
)

/** A code block as the renderer draws it, with a bar for its language and a copy button. */
@Composable
private fun AnswerCode(code: String, language: String?, style: TextStyle) {
    MarkdownCodeBackground(
        color = LocalMarkdownColors.current.codeBackground,
        shape = RoundedCornerShape(LocalMarkdownDimens.current.codeBackgroundCornerSize),
        modifier = Modifier.fillMaxWidth().padding(vertical = 8.dp),
        language = language,
        code = code,
    ) {
        Column {
            Row(
                Modifier.fillMaxWidth().padding(start = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    language.orEmpty(),
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.weight(1f),
                )
                CopyButton(code, "Copy code")
            }
            Text(
                code,
                style = style,
                modifier = Modifier
                    .horizontalScroll(rememberScrollState())
                    .padding(LocalMarkdownPadding.current.codeBlock),
            )
        }
    }
}

@Composable
internal fun CopyButton(text: String, description: String) {
    val context = LocalContext.current
    CompositionLocalProvider(LocalMinimumInteractiveComponentSize provides 32.dp) {
        IconButton(onClick = { copy(context, description, text) }, modifier = Modifier.size(32.dp)) {
            LoomIcon(
                LoomIcons.Copy,
                description,
                size = 16.dp,
                tint = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

/**
 * The styles of an answer: headings in title sizes rather than the
 * renderer's display sizes, which fill a phone's screen, and code in the
 * code font.
 */
@Composable
private fun answerTypography(): MarkdownTypography {
    val type = MaterialTheme.typography
    val code = LoomFonts.code
    return markdownTypography(
        h1 = type.headlineSmall,
        h2 = type.titleLarge,
        h3 = type.titleMedium,
        h4 = type.titleMedium,
        h5 = type.titleSmall,
        h6 = type.titleSmall,
        code = type.bodySmall.copy(fontFamily = code),
        inlineCode = type.bodyLarge.copy(fontFamily = code, fontSize = TextUnit.Unspecified),
    )
}

/**
 * A tool call: its status, name, and summary, and once opened its arguments
 * and output. The approval card above the prompt box shows a call that needs
 * approval, with the buttons to decide.
 */
@Composable
private fun ToolCall(
    item: ConversationItem.Tool,
    job: Pair<ULong, JobSummary?>? = null,
    onShowJob: (ULong) -> Unit = {},
    framed: Boolean = true,
) {
    val waiting = item.state == ToolState.WAITING_APPROVAL
    var expanded by remember(item.callId) { mutableStateOf(false) }
    val status = toolStatus(item.state)
    val header: @Composable RowScope.() -> Unit = {
        if (item.state == ToolState.RUNNING) {
            SpinningIcon(status.description, tint = status.color)
        } else {
            LoomIcon(status.icon, status.description, size = 16.dp, tint = status.color)
        }
        Text(
            item.name,
            fontFamily = LoomFonts.code,
            style = MaterialTheme.typography.labelLarge,
            color = MaterialTheme.colorScheme.primary.copy(
                alpha = if (item.state == ToolState.RUNNING) pulse() else 1f,
            ),
            maxLines = 1,
        )
        Text(
            item.summary.replace('\n', ' '),
            fontFamily = LoomFonts.code,
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f),
        )
        item.diffStat()?.takeIf { !it.isEmpty }?.let { DiffStatText(it) }
        job?.let { (id, summary) ->
            Text(
                summary?.let { "job $id · ${it.state}" } ?: "job $id",
                style = MaterialTheme.typography.labelSmall,
                color = if (summary?.running == true) {
                    LoomColors.onAccentContainer
                } else {
                    MaterialTheme.colorScheme.onSurfaceVariant
                },
                maxLines = 1,
                modifier = Modifier
                    .clip(LoomShapes.pill)
                    .background(
                        if (summary?.running == true) {
                            LoomColors.accentContainer
                        } else {
                            MaterialTheme.colorScheme.surfaceContainerHighest
                        },
                    )
                    .clickable { onShowJob(id) }
                    .padding(horizontal = 8.dp, vertical = 3.dp),
            )
        }
    }
    val body: (@Composable ColumnScope.() -> Unit)? = if (expanded) ({ ToolBody(item) }) else null
    if (framed) {
        Block(
            border = if (waiting) LoomColors.attention else null,
            expanded = expanded,
            onToggle = { expanded = !expanded },
            header = header,
            body = body,
        )
    } else {
        BlockContent(expanded, onToggle = { expanded = !expanded }, header, body)
    }
}

@Composable
private fun ToolGroup(tools: List<ShownItem>, jobs: List<JobSummary>, onShowJob: (ULong) -> Unit) {
    var open by rememberSaveable { mutableStateOf(false) }
    val calls = tools.map { it.item as ConversationItem.Tool }
    val summary = remember(calls) { toolsSummary(calls) }
    Block(
        expanded = open,
        onToggle = { open = !open },
        header = {
            LoomIcon(
                LoomIcons.Layers,
                null,
                size = 16.dp,
                tint = if (summary.failed > 0) MaterialTheme.colorScheme.error else LoomColors.success,
            )
            Text("${summary.count} tool calls", style = MaterialTheme.typography.labelLarge, maxLines = 1)
            Text(
                summary.names.joinToString(" · ") { (name, count) -> if (count > 1) "$name ×$count" else name },
                fontFamily = LoomFonts.code,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
            if (summary.failed > 0) {
                Text(
                    "${summary.failed} failed",
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.error,
                    maxLines = 1,
                )
            }
            if (!summary.diff.isEmpty) DiffStatText(summary.diff)
        },
        body = if (open) {
            {
                Column(Modifier.fillMaxWidth().padding(top = 2.dp)) {
                    for ((index, tool) in calls.withIndex()) {
                        if (index > 0) HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f))
                        ToolCall(
                            tool,
                            job = tool.job?.let { id -> id to jobs.firstOrNull { it.id == id } },
                            onShowJob = onShowJob,
                            framed = false,
                        )
                    }
                }
            }
        } else {
            null
        },
    )
}

@Composable
private fun DiffStatText(stat: DiffStat) {
    Text(
        buildAnnotatedString {
            withStyle(SpanStyle(color = LoomColors.success)) { append("+${stat.added}") }
            append(' ')
            withStyle(SpanStyle(color = MaterialTheme.colorScheme.error)) { append("−${stat.removed}") }
        },
        fontFamily = LoomFonts.code,
        style = MaterialTheme.typography.labelSmall,
        maxLines = 1,
    )
}

@Composable
private fun ToolBody(item: ConversationItem.Tool) {
    val waiting = item.state == ToolState.WAITING_APPROVAL
    item.approvalReason?.takeIf { waiting }?.let {
        Text(it, style = blockStyle(MaterialTheme.typography.bodySmall), color = LoomColors.attention)
    }
    when (val arguments = item.arguments) {
        is ToolArguments.Code -> CodeBlock(arguments.text)
        is ToolArguments.Diff -> DiffBlock(arguments.text)
        else -> {}
    }
    val diff = item.diff
    val result = item.result
    when {
        diff != null -> DiffBlock(diff)
        result != null -> if (result.isNotBlank()) CodeBlock(result, error = item.isError)
        item.output.isNotEmpty() -> CodeBlock(item.output, cut = item.outputTruncated)
    }
}

/** How a tool call's state shows: an icon in a color, described for screen readers. */
private class ToolStatus(val icon: Int, val color: Color, val description: String)

@Composable
private fun toolStatus(state: ToolState): ToolStatus = when (state) {
    ToolState.REQUESTED -> ToolStatus(LoomIcons.Loader, MaterialTheme.colorScheme.onSurfaceVariant, "Queued")
    ToolState.WAITING_APPROVAL -> ToolStatus(LoomIcons.TriangleAlert, LoomColors.warning, "Needs approval")
    ToolState.RUNNING -> ToolStatus(LoomIcons.LoaderCircle, MaterialTheme.colorScheme.primary, "Running")
    ToolState.SUCCEEDED -> ToolStatus(LoomIcons.CircleCheck, LoomColors.success, "Done")
    ToolState.FAILED -> ToolStatus(LoomIcons.CircleX, MaterialTheme.colorScheme.error, "Failed")
    ToolState.DENIED -> ToolStatus(LoomIcons.Ban, MaterialTheme.colorScheme.error, "Denied")
}

/** The most lines a block shows; earlier ones are counted instead, as on the desktop. */
private const val MAX_BLOCK_LINES = 400

/** The last [MAX_BLOCK_LINES] lines of `text`, saying how many were left out. */
private fun clip(text: String, cut: Boolean = false): String {
    val lines = text.trimEnd('\n').lines()
    val skipped = lines.size - MAX_BLOCK_LINES
    return when {
        skipped > 0 -> "… $skipped earlier lines hidden …\n" + lines.drop(skipped).joinToString("\n")
        cut -> "…\n" + lines.joinToString("\n")
        else -> lines.joinToString("\n")
    }
}

/** Monospaced text such as a command or output, scrolling within a bounded box. */
@Composable
private fun CodeBlock(text: String, error: Boolean = false, cut: Boolean = false) {
    val shown = remember(text, cut) { AnnotatedString(clip(text, cut)) }
    MonoBlock(shown, if (error) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurface)
}

/** Unified diff lines, added ones green, removed ones red, hunk headers apart. */
@Composable
private fun DiffBlock(diff: String) {
    val added = LoomColors.success
    val removed = MaterialTheme.colorScheme.error
    val hunk = LoomColors.hunk
    val shown = remember(diff, added, removed, hunk) {
        buildAnnotatedString {
            clip(diff).lines().forEachIndexed { ix, line ->
                if (ix > 0) append('\n')
                val color = when {
                    line.startsWith("+") && !line.startsWith("+++") -> added
                    line.startsWith("-") && !line.startsWith("---") -> removed
                    line.startsWith("@@") -> hunk
                    else -> null
                }
                if (color != null) withStyle(SpanStyle(color = color)) { append(line) } else append(line)
            }
        }
    }
    MonoBlock(shown, MaterialTheme.colorScheme.onSurface)
}

@Composable
private fun MonoBlock(text: AnnotatedString, color: Color) {
    SelectionContainer {
        Text(
            text,
            fontFamily = LoomFonts.code,
            style = blockStyle(MaterialTheme.typography.bodySmall),
            color = color,
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(max = 320.dp)
                .background(MaterialTheme.colorScheme.surfaceContainerHigh, RoundedCornerShape(6.dp))
                .verticalScroll(rememberScrollState())
                .horizontalScroll(rememberScrollState())
                .padding(horizontal = 6.dp, vertical = 4.dp),
        )
    }
}

@Composable
private fun Notice(item: ConversationItem.Notice) {
    val scheme = MaterialTheme.colorScheme
    val (icon, container, content) = when (item.level) {
        NoticeLevel.ERROR -> Triple(LoomIcons.CircleX, scheme.errorContainer, scheme.onErrorContainer)
        NoticeLevel.WARNING -> Triple(
            LoomIcons.TriangleAlert,
            LoomColors.attentionContainer,
            LoomColors.onAttentionContainer,
        )
        NoticeLevel.INFO -> Triple(LoomIcons.Info, scheme.surfaceContainerHigh, scheme.onSurfaceVariant)
    }
    Surface(
        shape = RoundedCornerShape(15.dp),
        color = container,
        contentColor = content,
        modifier = Modifier.fillMaxWidth().heightIn(min = 30.dp),
    ) {
        Row(
            Modifier.padding(start = LoomSpacing.inset, end = LoomSpacing.inset, top = 6.dp, bottom = 6.dp),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            LoomIcon(icon, null, Modifier.padding(top = 2.dp), size = 14.dp)
            Text(item.text, style = MaterialTheme.typography.labelMedium)
        }
    }
}
