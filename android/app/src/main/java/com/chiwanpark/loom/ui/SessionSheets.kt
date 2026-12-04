package com.chiwanpark.loom.ui

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import com.chiwanpark.loom.AgentLink
import com.chiwanpark.loom.ConversationState
import com.chiwanpark.loom.core.ConversationItem
import com.chiwanpark.loom.core.Model
import com.chiwanpark.loom.core.Policy
import com.chiwanpark.loom.core.Reasoning
import com.chiwanpark.loom.ui.components.DiscreteSlider
import com.chiwanpark.loom.ui.components.LoomSheet
import com.chiwanpark.loom.ui.components.SheetOption
import com.chiwanpark.loom.ui.components.SheetRadioOption
import com.chiwanpark.loom.ui.components.SheetSection
import com.chiwanpark.loom.ui.components.SheetTitle
import com.chiwanpark.loom.userMessage

enum class SessionSetting { Model, Reasoning, Policy, CommentGuard }

@Composable
fun SessionSettingSheet(
    link: AgentLink,
    setting: SessionSetting,
    model: String?,
    reasoning: Reasoning?,
    policy: Policy?,
    commentGuard: Boolean?,
    onModel: (String) -> Unit,
    onReasoning: (Reasoning) -> Unit,
    onPolicy: (Policy) -> Unit,
    onCommentGuard: (Boolean) -> Unit,
    onDismiss: () -> Unit,
) {
    LoomSheet(onDismiss = onDismiss) {
        when (setting) {
            SessionSetting.Model -> ModelPage(link, model, reasoning, onReasoning) { picked ->
                onDismiss()
                onModel(picked)
            }
            SessionSetting.Reasoning -> ReasoningPage(reasoning, onReasoning)
            SessionSetting.Policy -> PolicyPage(policy) { picked ->
                onDismiss()
                onPolicy(picked)
            }
            SessionSetting.CommentGuard -> CommentGuardPage(commentGuard) { picked ->
                onDismiss()
                onCommentGuard(picked)
            }
        }
    }
}

@Composable
internal fun ColumnScope.ReasoningPage(reasoning: Reasoning?, onReasoning: (Reasoning) -> Unit) {
    SheetTitle("Reasoning effort", subtitle = "More effort gives better answers to hard tasks, but takes more time.")
    SheetSection("Effort", value = reasoning?.let(::reasoningLabel)) {
        DiscreteSlider(Reasoning.entries, reasoning, ::reasoningLabel, onReasoning)
    }
}

@Composable
internal fun ColumnScope.PolicyPage(policy: Policy?, onPolicy: (Policy) -> Unit) {
    SheetTitle("Tool calls", subtitle = "For the tool calls of this session that no rule in the agent's policy matches.")
    for (choice in listOf(Policy.ASK, Policy.ALLOW, Policy.ALLOW_HARMFUL, Policy.DENY)) {
        SheetRadioOption(policyLabel(choice), policyDetail(choice), selected = policy == choice, onClick = {
            onPolicy(choice)
        })
    }
}

@Composable
internal fun ColumnScope.CommentGuardPage(commentGuard: Boolean?, onCommentGuard: (Boolean) -> Unit) {
    SheetTitle(
        "Comment guard",
        subtitle = "Whether the edit and write tools of this session check changes for new comments.",
    )
    for (choice in listOf(true, false)) {
        SheetRadioOption(
            commentGuardLabel(choice),
            commentGuardDetail(choice),
            selected = commentGuard == choice,
            onClick = { onCommentGuard(choice) },
        )
    }
}

@Composable
private fun ColumnScope.ModelPage(
    link: AgentLink,
    current: String?,
    reasoning: Reasoning?,
    onReasoning: (Reasoning) -> Unit,
    onPick: (String) -> Unit,
) {
    var models by remember { mutableStateOf<List<Model>?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(Unit) {
        try {
            models = link.connection().listModels()
        } catch (e: Exception) {
            if (e is kotlinx.coroutines.CancellationException) throw e
            error = e.userMessage()
        }
    }
    ModelChoices(models, error, current, reasoning, onReasoning, onPick)
}

@Composable
internal fun ColumnScope.ModelChoices(
    models: List<Model>?,
    error: String?,
    current: String?,
    reasoning: Reasoning?,
    onReasoning: (Reasoning) -> Unit,
    onPick: (String) -> Unit,
) {
    var filter by remember { mutableStateOf("") }
    SheetTitle("Model", subtitle = current)
    SheetSection("Reasoning effort", value = reasoning?.let(::reasoningLabel)) {
        DiscreteSlider(Reasoning.entries, reasoning, ::reasoningLabel, onReasoning)
    }
    SheetSection("Models")
    val all = models
    if (all != null && all.size > 8) {
        CompactTextField(
            value = filter,
            onValueChange = { filter = it },
            placeholder = "Find a model",
            maxLines = 1,
            modifier = Modifier.fillMaxWidth().padding(horizontal = LoomSpacing.sheetEdge, vertical = 4.dp),
        )
    }
    Box(Modifier.fillMaxWidth().heightIn(min = 120.dp, max = 520.dp), contentAlignment = Alignment.TopCenter) {
        when {
            error != null -> Text(
                error,
                color = MaterialTheme.colorScheme.error,
                modifier = Modifier.padding(20.dp),
            )
            all == null -> CircularProgressIndicator(Modifier.padding(24.dp))
            else -> {
                val words = filter.trim().lowercase().split(' ').filter { it.isNotEmpty() }
                val shown = all.filter { model ->
                    val haystack = "${model.displayName} ${model.modelRef} ${model.account.orEmpty()}".lowercase()
                    words.all { it in haystack }
                }
                if (shown.isEmpty()) {
                    Text(
                        "No model matches \"${filter.trim()}\".",
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.padding(20.dp),
                    )
                }
                LazyColumn {
                    items(shown, key = { it.modelRef }) { model ->
                        SheetOption(
                            model.displayName,
                            model.account?.let { "${model.modelRef} · $it" } ?: model.modelRef,
                            selected = current == model.modelRef,
                            onClick = { onPick(model.modelRef) },
                        )
                    }
                }
            }
        }
    }
}

@Composable
fun RewindSheet(conversation: ConversationState, onPick: (Long) -> Unit, onDismiss: () -> Unit) {
    val targets = conversation.items
        .filter { it.key >= conversation.rewindFrom && it.item is ConversationItem.User }
        .reversed()
    LoomSheet(onDismiss = onDismiss) {
        RewindPage(targets.map { it.key to it.item as ConversationItem.User }) { key ->
            onDismiss()
            onPick(key)
        }
    }
}

@Composable
internal fun ColumnScope.RewindPage(targets: List<Pair<Long, ConversationItem.User>>, onPick: (Long) -> Unit) {
    SheetTitle(
        "Rewind to before a message",
        subtitle = "The agent forgets the message and everything after it. Files in the workspace do not change.",
    )
    if (targets.isEmpty()) {
        Text(
            "There is no message to rewind to.",
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(horizontal = 20.dp, vertical = 16.dp),
        )
        return
    }
    LazyColumn(Modifier.heightIn(max = 520.dp)) {
        items(targets, key = { it.first }) { (key, user) ->
            val text = user.text.trim().ifEmpty {
                if (user.images.size == 1) "1 image" else "${user.images.size} images"
            }
            SheetOption(
                text.lines().joinToString(" ") { it.trim() },
                detail = null,
                selected = false,
                onClick = { onPick(key) },
                titleMaxLines = 2,
                role = Role.Button,
            )
        }
    }
}

fun policyLabel(policy: Policy): String = when (policy) {
    Policy.ASK -> "Ask"
    Policy.ALLOW -> "Allow"
    Policy.ALLOW_HARMFUL -> "Allow harmful"
    Policy.DENY -> "Deny"
}

private fun policyDetail(policy: Policy): String = when (policy) {
    Policy.ASK -> "Wait for your approval"
    Policy.ALLOW -> "Run them without asking, but ask for calls that may be harmful"
    Policy.ALLOW_HARMFUL -> "Run all of them without asking"
    Policy.DENY -> "Refuse them"
}

fun commentGuardLabel(enabled: Boolean): String = when (enabled) {
    true -> "On"
    false -> "Off"
}

private fun commentGuardDetail(enabled: Boolean): String = when (enabled) {
    true -> "Stop new comments, but allow changes to existing comments"
    false -> "Allow all comments"
}

fun reasoningLabel(reasoning: Reasoning): String = when (reasoning) {
    Reasoning.NONE -> "None"
    Reasoning.MINIMAL -> "Minimal"
    Reasoning.LOW -> "Low"
    Reasoning.MEDIUM -> "Medium"
    Reasoning.HIGH -> "High"
    Reasoning.XHIGH -> "Extra high"
}
