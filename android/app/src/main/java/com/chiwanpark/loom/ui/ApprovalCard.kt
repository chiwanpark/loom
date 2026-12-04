package com.chiwanpark.loom.ui

import androidx.compose.animation.animateContentSize
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.chiwanpark.loom.ShownItem
import com.chiwanpark.loom.core.ApprovalDecision
import com.chiwanpark.loom.core.ConversationItem
import com.chiwanpark.loom.core.ToolArguments
import com.chiwanpark.loom.core.ToolState
import com.chiwanpark.loom.ui.components.ButtonStyle
import com.chiwanpark.loom.ui.components.LoomButton

fun waitingApprovals(items: List<ShownItem>): List<ShownItem> =
    items.filter { (it.item as? ConversationItem.Tool)?.state == ToolState.WAITING_APPROVAL }

@Composable
fun ApprovalCard(
    waiting: List<ShownItem>,
    enabled: Boolean,
    onDecide: (String, ApprovalDecision) -> Unit,
    onShow: (Long) -> Unit,
) {
    val haptics = LocalHapticFeedback.current
    var seen by remember { mutableStateOf(waiting.size) }
    LaunchedEffect(waiting.size) {
        if (waiting.size > seen) haptics.performHapticFeedback(HapticFeedbackType.LongPress)
        seen = waiting.size
    }
    val first = waiting.firstOrNull() ?: return
    val tool = first.item as ConversationItem.Tool
    Surface(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = LoomSpacing.chatEdge, vertical = 4.dp)
            .semantics { liveRegion = LiveRegionMode.Polite },
        shape = LoomShapes.large,
        color = LoomColors.attentionContainer,
        contentColor = LoomColors.onAttentionContainer,
        border = BorderStroke(1.dp, LoomColors.attention.copy(alpha = 0.5f)),
    ) {
        Column(
            Modifier.animateContentSize().padding(LoomSpacing.inset),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Row(
                Modifier.fillMaxWidth().clickable(onClickLabel = "Show the tool call") { onShow(first.key) },
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                LoomIcon(LoomIcons.TriangleAlert, null, size = 18.dp, tint = LoomColors.attention)
                Text(
                    "Approve ${tool.name}?",
                    style = MaterialTheme.typography.titleSmall,
                    modifier = Modifier.weight(1f),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                if (waiting.size > 1) {
                    Text("1 of ${waiting.size}", style = MaterialTheme.typography.labelMedium)
                }
                LoomIcon(LoomIcons.ChevronRight, null, size = 16.dp)
            }
            approvalPreview(tool)?.let { preview ->
                Surface(
                    shape = LoomShapes.medium,
                    color = MaterialTheme.colorScheme.surface.copy(alpha = 0.6f),
                    contentColor = MaterialTheme.colorScheme.onSurface,
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Text(
                        preview,
                        fontFamily = LoomFonts.code,
                        style = blockStyle(MaterialTheme.typography.bodySmall),
                        maxLines = 4,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.padding(horizontal = 10.dp, vertical = 8.dp),
                    )
                }
            }
            tool.approvalReason?.let {
                Text(it, style = MaterialTheme.typography.bodySmall)
            }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                LoomButton(
                    "Allow",
                    { onDecide(tool.callId, ApprovalDecision.ALLOW) },
                    icon = LoomIcons.Check,
                    style = ButtonStyle.Attention,
                    enabled = enabled,
                    haptic = HapticFeedbackType.Confirm,
                    modifier = Modifier.weight(1f),
                )
                LoomButton(
                    "Always",
                    { onDecide(tool.callId, ApprovalDecision.ALLOW_FOR_SESSION) },
                    icon = LoomIcons.CheckCheck,
                    style = ButtonStyle.Outline,
                    enabled = enabled,
                    haptic = HapticFeedbackType.Confirm,
                    modifier = Modifier.weight(1f),
                )
                LoomButton(
                    "Deny",
                    { onDecide(tool.callId, ApprovalDecision.DENY) },
                    icon = LoomIcons.X,
                    style = ButtonStyle.Danger,
                    enabled = enabled,
                    haptic = HapticFeedbackType.Reject,
                    modifier = Modifier.weight(1f),
                )
            }
        }
    }
}

private fun approvalPreview(tool: ConversationItem.Tool): String? {
    val arguments = tool.arguments
    val text = when {
        arguments is ToolArguments.Code -> arguments.text
        tool.summary.isNotBlank() -> tool.summary
        arguments is ToolArguments.Diff -> arguments.text
        else -> null
    }
    return text?.trim()?.takeIf { it.isNotEmpty() }
}
