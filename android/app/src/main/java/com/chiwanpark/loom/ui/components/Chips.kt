package com.chiwanpark.loom.ui.components

import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.chiwanpark.loom.ui.LoomIcon
import com.chiwanpark.loom.ui.LoomShapes
import com.chiwanpark.loom.ui.LoomSpacing

@Composable
fun LoomChip(
    text: String,
    modifier: Modifier = Modifier,
    icon: Int? = null,
    trailingIcon: Int? = null,
    onClick: (() -> Unit)? = null,
    description: String? = null,
    container: Color = MaterialTheme.colorScheme.surfaceContainerHigh,
    content: Color = MaterialTheme.colorScheme.onSurfaceVariant,
) {
    val body: @Composable () -> Unit = {
        Row(
            Modifier.padding(start = if (icon != null) 8.dp else 10.dp, end = if (trailingIcon != null) 6.dp else 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            if (icon != null) LoomIcon(icon, null, size = 14.dp)
            Text(
                text,
                style = MaterialTheme.typography.labelMedium,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f, fill = false),
            )
            if (trailingIcon != null) LoomIcon(trailingIcon, null, size = 14.dp)
        }
    }
    val semantics = Modifier.semantics(mergeDescendants = true) {
        if (description != null) contentDescription = "$description: $text"
    }
    if (onClick != null) {
        Surface(
            onClick = onClick,
            modifier = modifier.heightIn(min = 30.dp).widthIn(max = 320.dp).then(semantics),
            shape = LoomShapes.pill,
            color = container,
            contentColor = content,
            content = body,
        )
    } else {
        Surface(
            modifier = modifier.heightIn(min = 30.dp).widthIn(max = 320.dp).then(semantics),
            shape = LoomShapes.pill,
            color = container,
            contentColor = content,
            content = body,
        )
    }
}

data class Choice(val label: String, val icon: Int? = null)

@Composable
fun ChoiceChips(choices: List<Choice>, selected: Int, onSelect: (Int) -> Unit, modifier: Modifier = Modifier) {
    val scheme = MaterialTheme.colorScheme
    Row(
        modifier
            .fillMaxWidth()
            .horizontalScroll(rememberScrollState())
            .selectableGroup()
            .padding(horizontal = LoomSpacing.edge, vertical = 6.dp),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        choices.forEachIndexed { index, choice ->
            val chosen = index == selected
            LoomChip(
                choice.label,
                icon = choice.icon,
                onClick = { onSelect(index) },
                container = if (chosen) scheme.secondaryContainer else scheme.surfaceContainerHigh,
                content = if (chosen) scheme.onSecondaryContainer else scheme.onSurfaceVariant,
                modifier = Modifier.heightIn(min = 36.dp).semantics { this.selected = chosen },
            )
        }
    }
}
