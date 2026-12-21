package com.chiwanpark.loom.ui

import android.content.res.Configuration
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import com.android.tools.screenshot.PreviewTest
import com.chiwanpark.loom.core.JobSummary
import com.chiwanpark.loom.ui.components.SheetHandle

private fun job(id: Long, command: String, detail: String, running: Boolean, succeeded: Boolean = false) = JobSummary(
    id = id.toULong(),
    session = "s1",
    command = command,
    title = command,
    state = if (running) "running" else if (succeeded) "exit code 0" else "exit code 1",
    detail = detail,
    running = running,
    succeeded = succeeded,
    log = "/home/dev/.local/share/loom/jobs/a3dc488b/$id.log",
)

private val sampleJobs = listOf(
    job(7, "cargo test --workspace", "Job 7 · running for 1m 12s", running = true),
    job(6, "npm run dev", "Job 6 · running for 14m 3s", running = true),
    job(5, "./gradlew :app:assembleDebug", "Job 5 · exit code 0 · ran 2m 45s · 3 min ago", running = false, succeeded = true),
    job(4, "cargo clippy --all-targets", "Job 4 · exit code 101 · ran 48s · 12 min ago", running = false),
)

private val sampleOutput = buildList {
    add("   Compiling loom-proto v0.16.0 (/workspaces/loom/crates/loom-proto)")
    add("   Compiling loom-tools v0.16.0 (/workspaces/loom/crates/loom-tools)")
    add("    Finished `test` profile [unoptimized] target(s) in 41.20s")
    add("     Running unittests src/lib.rs (target/debug/deps/loom_tools-6f1c2a)")
    add("")
    add("running 128 tests")
    for (name in listOf("jobs::read_output_tail", "jobs::stop_running", "jobs::redacts_secrets", "shell::timeout", "shell::background")) {
        add("test $name ... ok")
    }
    add("test files::follows_policy_outside_workspace ... ok")
    add("test files::reads_markdown ... ok")
    add("")
    add("test result: ok. 128 passed; 0 failed; 0 ignored; finished in 3.41s")
    add("")
    add("     Running unittests src/lib.rs (target/debug/deps/loom_agent_core-91ab0e)")
    add("")
    add("running 54 tests")
    add("test connection::read_job_output ... ok")
}.joinToString("\n")

@Composable
private fun JobsSheet(content: @Composable () -> Unit) {
    Box(Modifier.fillMaxSize()) {
        Column(Modifier.fillMaxSize()) {
            LoomTopBar("Fix the login form", subtitle = "loom / fix-login", onBack = {})
        }
        Box(Modifier.matchParentSize().background(Color.Black.copy(alpha = 0.32f)))
        Surface(
            modifier = Modifier.align(Alignment.BottomCenter).fillMaxWidth().height(520.dp),
            shape = RoundedCornerShape(topStart = 28.dp, topEnd = 28.dp),
            color = MaterialTheme.colorScheme.surfaceContainerLow,
        ) {
            Column(Modifier.fillMaxSize()) {
                SheetHandle()
                PanelChips(CodespacePanel.JOBS, running = 2, onPanel = {})
                Box(Modifier.weight(1f).fillMaxWidth()) { content() }
            }
        }
    }
}

@Composable
private fun JobList() = JobsSheet {
    Column(Modifier.fillMaxSize()) {
        PanelHeader("/workspaces/loom", isPath = true) {}
        for (job in sampleJobs) {
            JobRow(job, session = "Fix the login form", stopping = false, onClick = {}, onStop = {})
        }
    }
}

@Composable
private fun JobLog() = JobsSheet {
    JobOutput(
        sampleJobs.first(),
        session = "Fix the login form",
        output = Loaded.Ready(sampleOutput),
        stopping = false,
        onBack = {},
        onStop = {},
    )
}

@PreviewTest
@Preview(name = "Jobs, light", widthDp = 392, heightDp = 860, showBackground = true)
@Composable
fun JobsLight() = PreviewTheme(dark = false) { JobList() }

@PreviewTest
@Preview(name = "Job output, light", widthDp = 392, heightDp = 860, showBackground = true)
@Composable
fun JobOutputLight() = PreviewTheme(dark = false) { JobLog() }

@PreviewTest
@Preview(
    name = "Job output, dark",
    widthDp = 392,
    heightDp = 860,
    showBackground = true,
    uiMode = Configuration.UI_MODE_NIGHT_YES,
)
@Composable
fun JobOutputDark() = PreviewTheme(dark = true) { JobLog() }
