package com.chiwanpark.loom.ui

import com.chiwanpark.loom.ShownItem
import com.chiwanpark.loom.core.ConversationItem
import com.chiwanpark.loom.core.ToolArguments
import com.chiwanpark.loom.core.ToolState

sealed interface ConversationRow {
    val key: Long

    data class Single(val shown: ShownItem) : ConversationRow {
        override val key: Long get() = shown.key
    }

    data class Tools(val tools: List<ShownItem>) : ConversationRow {
        override val key: Long get() = tools.first().key
    }
}

fun ConversationItem.Tool.finished(): Boolean = when (state) {
    ToolState.SUCCEEDED, ToolState.FAILED, ToolState.DENIED -> true
    ToolState.REQUESTED, ToolState.WAITING_APPROVAL, ToolState.RUNNING -> false
}

fun conversationRows(items: List<ShownItem>): List<ConversationRow> {
    val rows = ArrayList<ConversationRow>(items.size)
    val run = ArrayList<ShownItem>()
    fun flush() {
        when (run.size) {
            0 -> {}
            1 -> rows.add(ConversationRow.Single(run[0]))
            else -> rows.add(ConversationRow.Tools(run.toList()))
        }
        run.clear()
    }
    for (shown in items) {
        val item = shown.item
        if (item is ConversationItem.Tool && item.finished()) {
            run.add(shown)
        } else {
            flush()
            rows.add(ConversationRow.Single(shown))
        }
    }
    flush()
    return rows
}

data class DiffStat(val added: Int, val removed: Int) {
    operator fun plus(other: DiffStat) = DiffStat(added + other.added, removed + other.removed)

    val isEmpty: Boolean get() = added == 0 && removed == 0
}

fun diffStat(diff: String): DiffStat {
    var added = 0
    var removed = 0
    for (line in diff.lineSequence()) {
        when {
            line.startsWith("+++") || line.startsWith("---") -> {}
            line.startsWith("+") -> added++
            line.startsWith("-") -> removed++
        }
    }
    return DiffStat(added, removed)
}

fun ConversationItem.Tool.diffStat(): DiffStat? {
    val text = diff ?: (arguments as? ToolArguments.Diff)?.text ?: return null
    return diffStat(text)
}

data class ToolsSummary(
    val count: Int,
    val names: List<Pair<String, Int>>,
    val diff: DiffStat,
    val failed: Int,
)

fun toolsSummary(tools: List<ConversationItem.Tool>): ToolsSummary {
    val names = LinkedHashMap<String, Int>()
    var diff = DiffStat(0, 0)
    var failed = 0
    for (tool in tools) {
        names[tool.name] = (names[tool.name] ?: 0) + 1
        tool.diffStat()?.let { diff += it }
        if (tool.state == ToolState.FAILED || tool.state == ToolState.DENIED || tool.isError) failed++
    }
    return ToolsSummary(
        count = tools.size,
        names = names.entries.sortedByDescending { it.value }.map { it.key to it.value },
        diff = diff,
        failed = failed,
    )
}
