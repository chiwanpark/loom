package com.chiwanpark.loom.ui.components

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Slider
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.dp
import kotlin.math.roundToInt

@Composable
fun <T> DiscreteSlider(
    choices: List<T>,
    selected: T?,
    label: (T) -> String,
    onSelect: (T) -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
) {
    val haptics = LocalHapticFeedback.current
    val index = choices.indexOf(selected)
    var dragging by remember { mutableStateOf<Int?>(null) }
    val shown = dragging ?: index.coerceAtLeast(0)
    Column(modifier.fillMaxWidth()) {
        Slider(
            value = shown.toFloat(),
            onValueChange = { value ->
                val step = value.roundToInt().coerceIn(0, choices.lastIndex)
                if (step != shown) haptics.performHapticFeedback(HapticFeedbackType.SegmentTick)
                dragging = step
            },
            onValueChangeFinished = {
                dragging?.let { step -> if (step != index) onSelect(choices[step]) }
                dragging = null
            },
            valueRange = 0f..choices.lastIndex.toFloat(),
            steps = (choices.size - 2).coerceAtLeast(0),
            enabled = enabled && index >= 0,
            modifier = Modifier.semantics { stateDescription = label(choices[shown]) },
        )
        Row(Modifier.fillMaxWidth().padding(horizontal = 4.dp)) {
            Text(
                label(choices.first()),
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Spacer(Modifier.weight(1f))
            Text(
                label(choices.last()),
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}
