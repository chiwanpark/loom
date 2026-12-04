package com.chiwanpark.loom.ui

import android.content.res.Configuration
import android.graphics.Bitmap
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import com.android.tools.screenshot.PreviewTest
import com.chiwanpark.loom.ConversationState
import com.chiwanpark.loom.DraftImage
import com.chiwanpark.loom.ShownItem
import com.chiwanpark.loom.core.ConversationItem
import com.chiwanpark.loom.core.Delivery
import com.chiwanpark.loom.core.ImageData
import com.chiwanpark.loom.core.Model
import com.chiwanpark.loom.core.NoticeLevel
import com.chiwanpark.loom.core.Policy
import com.chiwanpark.loom.core.Reasoning
import com.chiwanpark.loom.core.SessionStatus
import com.chiwanpark.loom.core.SlashCommand
import com.chiwanpark.loom.core.SlashSuggestion
import com.chiwanpark.loom.core.ToolArguments
import com.chiwanpark.loom.core.ToolState
import com.chiwanpark.loom.core.WaitingMessage
import com.chiwanpark.loom.ui.components.ButtonSize
import com.chiwanpark.loom.ui.components.ButtonStyle
import com.chiwanpark.loom.ui.components.DiscreteSlider
import com.chiwanpark.loom.ui.components.IconAction
import com.chiwanpark.loom.ui.components.LoomButton
import com.chiwanpark.loom.ui.components.LoomChip
import com.chiwanpark.loom.ui.components.SheetHandle
import com.chiwanpark.loom.ui.components.SheetRadioOption

@Composable
internal fun PreviewTheme(dark: Boolean, content: @Composable () -> Unit) {
    CompositionLocalProvider(LocalLoomPalette provides if (dark) LoomPalette.Dark else LoomPalette.Light) {
        MaterialTheme(colorScheme = if (dark) darkColorScheme() else lightColorScheme()) {
            Surface(color = MaterialTheme.colorScheme.background, content = content)
        }
    }
}

private fun tool(
    key: Long,
    name: String,
    summary: String,
    state: ToolState = ToolState.SUCCEEDED,
    arguments: ToolArguments = ToolArguments.None,
    diff: String? = null,
    output: String = "",
    reason: String? = null,
) = ShownItem(
    key,
    ConversationItem.Tool(
        callId = "call-$key",
        name = name,
        summary = summary,
        label = name,
        arguments = arguments,
        state = state,
        approvalReason = reason,
        output = output,
        outputTruncated = false,
        result = null,
        diff = diff,
        isError = false,
        job = null,
    ),
)

private fun busyConversation() = ConversationState("preview").apply {
    items.addAll(
        listOf(
            ShownItem(1, ConversationItem.User("Make the jobs panel show how long each job ran.", emptyList())),
            ShownItem(
                2,
                ConversationItem.Assistant(
                    text = "I will look at the jobs panel first, then add the duration.",
                    reasoning = "The panel lists jobs.",
                    streaming = false,
                ),
            ),
            tool(3, "read", "android/app/src/main/java/com/chiwanpark/loom/ui/JobsPanel.kt"),
            tool(4, "shell", "rg -n \"JobSummary\" crates"),
            tool(5, "edit", "crates/loom-mobile/src/jobs.rs", diff = "@@ -1,3 +1,5 @@\n-a\n+b\n+c\n+d"),
            tool(6, "edit", "android/app/src/main/java/com/chiwanpark/loom/ui/JobsPanel.kt", diff = "-x\n+y\n+z"),
            tool(7, "shell", "cargo test -p loom-mobile", state = ToolState.RUNNING, output = "Compiling loom-mobile"),
            tool(
                8,
                "shell",
                "git push origin HEAD",
                state = ToolState.WAITING_APPROVAL,
                arguments = ToolArguments.Code("git push origin HEAD", "bash"),
                reason = "No rule allows git push.",
            ),
        ),
    )
    loaded = true
    status = SessionStatus.WAITING_APPROVAL
    model = "anthropic/claude-opus-4-5"
    reasoning = Reasoning.HIGH
    policy = Policy.ASK
    commentGuard = true
    contextTokens = 48_200u
    contextWindow = 1_000_000u
    waiting = listOf(WaitingMessage(1u, "Also update the docs.", Delivery.QUEUE))
}

private fun idleConversation() = ConversationState("preview").apply {
    items.addAll(
        listOf(
            ShownItem(1, ConversationItem.User("Run the tests and fix what fails.", emptyList())),
            tool(2, "shell", "cargo test --workspace"),
            tool(3, "read", "crates/loom-tools/src/shell.rs (lines 1-120)"),
            tool(4, "edit", "crates/loom-tools/src/shell.rs", diff = "-old\n+new\n+more"),
            tool(5, "shell", "cargo test --workspace"),
            ShownItem(
                6,
                ConversationItem.Assistant(
                    text = "All tests pass now. The `shell` tool closed its pipe too early; " +
                        "it now waits for the child process.\n\n```rust\nchild.wait().await?;\n```",
                    reasoning = "",
                    streaming = false,
                ),
            ),
            ShownItem(7, ConversationItem.Notice(NoticeLevel.INFO, "Context compacted.")),
            ShownItem(
                8,
                ConversationItem.Notice(
                    NoticeLevel.ERROR,
                    "The model API returned 529 Overloaded. The turn stopped; run /continue to try again.",
                ),
            ),
        ),
    )
    loaded = true
    status = SessionStatus.IDLE
    model = "openai/gpt-5.1-codex"
    reasoning = Reasoning.MEDIUM
    policy = Policy.ALLOW_HARMFUL
    commentGuard = false
    contextTokens = 12_400u
    contextWindow = 272_000u
}

@Composable
private fun Session(
    conversation: ConversationState,
    draft: String,
    images: List<DraftImage> = emptyList(),
    suggestions: List<SlashSuggestion> = emptyList(),
) {
    val busy = conversation.status != SessionStatus.IDLE && conversation.status != SessionStatus.COMPLETED
    Column(Modifier.fillMaxSize()) {
        Box(Modifier.weight(1f).fillMaxWidth()) {
            Messages(
                conversation,
                onLoadEarlier = {},
                onRewind = {},
                jobs = emptyList(),
                onShowJob = {},
                showing = null,
                onShown = {},
            )
        }
        ApprovalCard(waitingApprovals(conversation.items), enabled = true, onDecide = { _, _ -> }, onShow = {})
        WaitingMessages(conversation.waiting, enabled = true, onTakeBack = {})
        Composer(
            text = draft,
            onTextChange = {},
            images = images,
            onAttach = {},
            onRemoveImage = {},
            busy = busy,
            enabled = true,
            suggestions = suggestions,
            onRunSuggestion = {},
            onCompleteSuggestion = {},
            onSend = {},
            onStop = {},
            controls = {
                SessionControls(
                    model = conversation.model,
                    reasoning = conversation.reasoning,
                    policy = conversation.policy,
                    commentGuard = conversation.commentGuard,
                    contextTokens = conversation.contextTokens,
                    contextWindow = conversation.contextWindow,
                    enabled = true,
                    onModel = {},
                    onPolicy = {},
                    onCommentGuard = {},
                )
            },
        )
    }
}

private fun suggestion(
    command: SlashCommand,
    name: String,
    description: String,
    argument: String? = null,
    unavailable: String? = null,
) = SlashSuggestion(
    command = command,
    usage = listOfNotNull("/$name", argument).joinToString(" "),
    description = description,
    completion = if (argument != null) "/$name " else "/$name",
    takesArgument = argument != null,
    unavailable = unavailable,
)

private val sampleSuggestions = listOf(
    suggestion(SlashCommand.COMPACT, "compact", "Summarize the earlier turns to free context", "[focus]"),
    suggestion(SlashCommand.CLEAR, "clear", "Start the conversation again"),
    suggestion(SlashCommand.REWIND, "rewind", "Go back to before one of your messages"),
    suggestion(
        SlashCommand.CONTINUE,
        "continue",
        "Continue the last turn after an interrupt or a failure",
        unavailable = "The last turn was not interrupted and did not fail",
    ),
    suggestion(SlashCommand.MODEL, "model", "Choose the model of this session"),
    suggestion(SlashCommand.EFFORT, "effort", "Set the reasoning effort of this session", "[none|minimal|low|medium|high|xhigh]"),
)

private fun sampleImage(color: Int): DraftImage {
    val bitmap = Bitmap.createBitmap(64, 64, Bitmap.Config.ARGB_8888).apply { eraseColor(color) }
    return DraftImage(ImageData("image/png", ByteArray(0)), bitmap)
}

@PreviewTest
@Preview(name = "Busy, light", widthDp = 392, heightDp = 860, showBackground = true)
@Composable
fun BusySessionLight() = PreviewTheme(dark = false) { Session(busyConversation(), draft = "") }

@PreviewTest
@Preview(
    name = "Busy, dark",
    widthDp = 392,
    heightDp = 860,
    showBackground = true,
    uiMode = Configuration.UI_MODE_NIGHT_YES,
)
@Composable
fun BusySessionDark() = PreviewTheme(dark = true) { Session(busyConversation(), draft = "") }

@PreviewTest
@Preview(name = "Idle, light", widthDp = 392, heightDp = 860, showBackground = true)
@Composable
fun IdleSessionLight() = PreviewTheme(dark = false) {
    Session(
        idleConversation(),
        draft = "Now open a pull request",
        images = listOf(sampleImage(0xFF2AA889.toInt()), sampleImage(0xFFEDB443.toInt())),
    )
}

@PreviewTest
@Preview(
    name = "Idle, dark",
    widthDp = 392,
    heightDp = 860,
    showBackground = true,
    uiMode = Configuration.UI_MODE_NIGHT_YES,
)
@Composable
fun IdleSessionDark() = PreviewTheme(dark = true) { Session(idleConversation(), draft = "") }

@PreviewTest
@Preview(name = "Slash menu, light", widthDp = 392, heightDp = 860, showBackground = true)
@Composable
fun SlashMenuLight() = PreviewTheme(dark = false) {
    Session(idleConversation(), draft = "/", suggestions = sampleSuggestions)
}

@PreviewTest
@Preview(
    name = "Slash menu, dark",
    widthDp = 392,
    heightDp = 860,
    showBackground = true,
    uiMode = Configuration.UI_MODE_NIGHT_YES,
)
@Composable
fun SlashMenuDark() = PreviewTheme(dark = true) {
    Session(idleConversation(), draft = "/", suggestions = sampleSuggestions)
}

private val sampleModels = listOf(
    Model("anthropic/claude-opus-4-5", "Claude Opus 4.5", "anthropic", null),
    Model("anthropic/claude-sonnet-4-5", "Claude Sonnet 4.5", "anthropic", null),
    Model("openai/gpt-5.1-codex", "GPT-5.1 Codex", "openai", "work"),
    Model("openai/gpt-5.1", "GPT-5.1", "openai", "work"),
    Model("google/gemini-3-pro", "Gemini 3 Pro", "google", null),
    Model("copilot/gpt-5-mini", "GPT-5 mini", "copilot", "personal"),
    Model("anthropic/claude-haiku-4-5", "Claude Haiku 4.5", "anthropic", null),
    Model("openai/gpt-5.1-codex-mini", "GPT-5.1 Codex mini", "openai", "work"),
    Model("opencode-go/kimi-k2", "Kimi K2", "opencode-go", null),
    Model("opencode-go/glm-4.6", "GLM 4.6", "opencode-go", null),
)

@Composable
private fun ModelSheetOverSession(models: List<Model>) {
    Box(Modifier.fillMaxSize()) {
        Session(idleConversation(), draft = "")
        Box(Modifier.matchParentSize().background(Color.Black.copy(alpha = 0.32f)))
        Surface(
            modifier = Modifier.align(Alignment.BottomCenter).fillMaxWidth(),
            shape = RoundedCornerShape(topStart = 28.dp, topEnd = 28.dp),
            color = MaterialTheme.colorScheme.surfaceContainerLow,
        ) {
            Column(Modifier.padding(bottom = 12.dp)) {
                SheetHandle()
                ModelChoices(
                    models = models,
                    error = null,
                    current = "openai/gpt-5.1-codex",
                    reasoning = Reasoning.MEDIUM,
                    onReasoning = {},
                    onPick = {},
                )
            }
        }
    }
}

@PreviewTest
@Preview(name = "Model sheet, light", widthDp = 392, heightDp = 860, showBackground = true)
@Composable
fun ModelSheetLight() = PreviewTheme(dark = false) { ModelSheetOverSession(sampleModels.take(6)) }

@PreviewTest
@Preview(
    name = "Model sheet, dark",
    widthDp = 392,
    heightDp = 860,
    showBackground = true,
    uiMode = Configuration.UI_MODE_NIGHT_YES,
)
@Composable
fun ModelSheetDark() = PreviewTheme(dark = true) { ModelSheetOverSession(sampleModels) }

@PreviewTest
@Preview(name = "Setting sheets", widthDp = 392, heightDp = 860, showBackground = true)
@Composable
fun SettingSheetsLight() = PreviewTheme(dark = false) {
    Column(Modifier.background(MaterialTheme.colorScheme.surfaceContainerLow)) {
        SheetHandle()
        ReasoningPage(Reasoning.HIGH) {}
        SheetHandle()
        PolicyPage(Policy.ASK) {}
    }
}

@PreviewTest
@Preview(name = "Rewind sheet", widthDp = 392, heightDp = 520, showBackground = true)
@Composable
fun RewindSheetLight() = PreviewTheme(dark = false) {
    Column(Modifier.background(MaterialTheme.colorScheme.surfaceContainerLow)) {
        SheetHandle()
        RewindPage(
            listOf(
                3L to ConversationItem.User("Also update the docs, and check the links in doc/android.md.", emptyList()),
                1L to ConversationItem.User("Make the jobs panel show how long each job ran.", emptyList()),
            ),
            onPick = {},
        )
    }
}

@PreviewTest
@Preview(name = "Components, light", widthDp = 392, heightDp = 520, showBackground = true)
@Composable
fun ComponentsLight() = PreviewTheme(dark = false) { Components() }

@PreviewTest
@Preview(
    name = "Components, dark",
    widthDp = 392,
    heightDp = 520,
    showBackground = true,
    uiMode = Configuration.UI_MODE_NIGHT_YES,
)
@Composable
fun ComponentsDark() = PreviewTheme(dark = true) { Components() }

@Composable
private fun Components() {
    Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            LoomButton("Primary", {}, icon = LoomIcons.Check)
            LoomButton("Accent", {}, style = ButtonStyle.Accent)
            LoomButton("Tonal", {}, style = ButtonStyle.Tonal)
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            LoomButton("Attention", {}, style = ButtonStyle.Attention)
            LoomButton("Danger", {}, icon = LoomIcons.X, style = ButtonStyle.Danger)
            LoomButton("Outline", {}, style = ButtonStyle.Outline)
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            LoomButton("Small", {}, size = ButtonSize.Small, style = ButtonStyle.Tonal, icon = LoomIcons.ArrowDown)
            LoomButton("Disabled", {}, enabled = false)
            IconAction(LoomIcons.ArrowUp, "Send", {}, style = ButtonStyle.Accent)
            IconAction(LoomIcons.Stop, "Stop", {}, style = ButtonStyle.Danger)
            IconAction(LoomIcons.ImagePlus, "Attach", {})
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            LoomChip("Queue", icon = LoomIcons.ListEnd, onClick = {})
            LoomChip("48k", icon = LoomIcons.Gauge)
        }
        DiscreteSlider(Reasoning.entries, Reasoning.HIGH, ::reasoningLabel, {})
        SheetRadioOption("On", "Stop new comments", selected = true, onClick = {})
        WorkingDots()
    }
}
