package com.chiwanpark.loom.ui

import android.content.ClipData
import android.content.ClipboardManager
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.chiwanpark.loom.AgentLink
import com.chiwanpark.loom.LinkState
import com.chiwanpark.loom.core.JobSummary
import com.chiwanpark.loom.userMessage
import kotlinx.coroutines.delay

private const val JOBS_POLL_MS = 2_000L
private const val OUTPUT_LINES = 400

@Composable
fun JobsPanel(link: AgentLink, selected: ULong?, onSelect: (ULong?) -> Unit, snackbar: SnackbarHostState) {
    val scope = rememberCoroutineScope()
    val connected = link.state == LinkState.Connected
    var jobs by remember(link) { mutableStateOf(link.jobs) }
    var output by remember(link, selected) { mutableStateOf<Loaded<String>>(Loaded.Loading) }
    var stopping by remember(link) { mutableStateOf(setOf<ULong>()) }
    val shown = selected?.let { id -> jobs.firstOrNull { it.id == id } }

    LaunchedEffect(link, connected, link.jobs) {
        while (true) {
            jobs = if (connected) runCatching { link.connection().jobs() }.getOrDefault(link.jobs) else link.jobs
            stopping = stopping.filter { id -> jobs.any { it.id == id && it.running } }.toSet()
            delay(JOBS_POLL_MS)
        }
    }
    LaunchedEffect(link, selected, connected, shown?.running) {
        if (selected == null || !connected) return@LaunchedEffect
        while (true) {
            output = try {
                Loaded.Ready(link.connection().readJobOutput(selected))
            } catch (e: kotlinx.coroutines.CancellationException) {
                throw e
            } catch (e: Exception) {
                Loaded.Failed(e.userMessage())
            }
            if (shown?.running != true) break
            delay(JOBS_POLL_MS)
        }
    }

    fun stop(job: JobSummary) {
        stopping = stopping + job.id
        scope.attempt(snackbar) {
            try {
                link.connection().stopJob(job.id)
            } catch (e: Exception) {
                stopping = stopping - job.id
                throw e
            }
        }
    }

    fun sessionTitle(job: JobSummary): String =
        link.sessions.firstOrNull { it.id == job.session }?.title ?: "Session ${job.session.take(8)}"

    if (shown != null) {
        key(shown.id) {
            JobOutput(
                shown,
                session = sessionTitle(shown),
                output = output,
                stopping = shown.id in stopping,
                onBack = { onSelect(null) },
                onStop = { stop(shown) },
            )
        }
        return
    }

    Column(Modifier.fillMaxSize()) {
        PanelHeader(link.workspace, isPath = true) {}
        LazyColumn(Modifier.fillMaxSize()) {
            if (jobs.isEmpty()) {
                item(key = "empty") {
                    JobsNote(
                        "No background jobs. A session starts one when it runs a long command, " +
                            "such as a server or a build, in the background.",
                    )
                }
            }
            items(jobs, key = { "j/${it.id}" }) { job ->
                JobRow(
                    job,
                    session = sessionTitle(job),
                    stopping = job.id in stopping,
                    onClick = { onSelect(job.id) },
                    onStop = { stop(job) },
                )
            }
        }
    }
}

@Composable
internal fun JobOutput(
    job: JobSummary,
    session: String,
    output: Loaded<String>,
    stopping: Boolean,
    onBack: () -> Unit,
    onStop: () -> Unit,
) {
    val context = LocalContext.current
    val vertical = rememberScrollState()
    var follow by remember { mutableStateOf(true) }
    LaunchedEffect(vertical) {
        snapshotFlow { vertical.value >= vertical.maxValue }.collect { atEnd ->
            if (vertical.isScrollInProgress) follow = atEnd
        }
    }
    LaunchedEffect(vertical) {
        snapshotFlow { vertical.maxValue }.collect { if (follow) vertical.scrollTo(it) }
    }
    val text = when (output) {
        Loaded.Loading -> "Reading the output…"
        is Loaded.Failed -> "Could not read the output: ${output.message}"
        is Loaded.Ready -> output.value.lines().takeLast(OUTPUT_LINES).joinToString("\n")
            .ifEmpty { "No output yet." }
    }

    Column(Modifier.fillMaxSize()) {
        PanelHeader(
            job.title,
            leading = { IconButton(onClick = onBack) { LoomIcon(LoomIcons.Back, "Back to the jobs") } },
        ) {
            IconButton(onClick = {
                val copied = (output as? Loaded.Ready)?.value.orEmpty()
                context.getSystemService(ClipboardManager::class.java)
                    ?.setPrimaryClip(ClipData.newPlainText("Output", copied))
            }) { LoomIcon(LoomIcons.Copy, "Copy the output") }
            if (job.running) {
                IconButton(onClick = onStop, enabled = !stopping) { LoomIcon(LoomIcons.Stop, "Stop the job") }
            }
        }
        JobsNote("${job.detail} · $session")
        JobsNote("Full output: ${job.log}")
        Text(
            text,
            fontFamily = LoomFonts.code,
            style = MaterialTheme.typography.bodySmall,
            softWrap = false,
            modifier = Modifier
                .fillMaxWidth()
                .weight(1f)
                .padding(horizontal = LoomSpacing.edge, vertical = 8.dp)
                .clip(RoundedCornerShape(6.dp))
                .background(MaterialTheme.colorScheme.surfaceVariant)
                .verticalScroll(vertical)
                .horizontalScroll(rememberScrollState())
                .padding(8.dp),
        )
    }
}

@Composable
internal fun JobRow(
    job: JobSummary,
    session: String,
    stopping: Boolean,
    onClick: () -> Unit,
    onStop: () -> Unit,
) {
    Row(
        Modifier
            .fillMaxWidth()
            .background(MaterialTheme.colorScheme.surface)
            .clickable(onClick = onClick)
            .padding(start = 16.dp, end = 4.dp, top = 4.dp, bottom = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        when {
            job.running -> SpinningIcon(job.state, tint = MaterialTheme.colorScheme.primary)
            job.succeeded -> LoomIcon(LoomIcons.CircleCheck, job.state, size = 16.dp, tint = LoomColors.success)
            else -> LoomIcon(LoomIcons.CircleX, job.state, size = 16.dp, tint = MaterialTheme.colorScheme.error)
        }
        Column(Modifier.weight(1f)) {
            Text(
                job.title,
                fontFamily = LoomFonts.code,
                style = MaterialTheme.typography.bodyMedium,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                "${job.detail} · $session",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
        }
        if (job.running) {
            IconButton(onClick = onStop, enabled = !stopping) { LoomIcon(LoomIcons.Stop, "Stop the job") }
        }
    }
}

@Composable
private fun JobsNote(text: String) {
    Text(
        text,
        style = MaterialTheme.typography.bodySmall,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 6.dp),
    )
}
