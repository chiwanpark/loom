package com.chiwanpark.loom.ui.components

import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import com.chiwanpark.loom.ui.LoomIcons
import java.util.Locale

data class NumberRange(
    val min: Double,
    val max: Double? = null,
    val step: Double = 1.0,
    val decimals: Boolean = false,
) {
    fun accepts(text: String): Boolean =
        text.all { it.isDigit() || (decimals && it == '.') } && text.count { it == '.' } <= 1

    fun clamp(value: Double): Double = value.coerceAtLeast(min).let { v -> max?.let { v.coerceAtMost(it) } ?: v }

    fun stepped(text: String, steps: Int): String {
        val current = text.toDoubleOrNull() ?: return format(min)
        return format(clamp(current + steps * step))
    }

    fun format(value: Double): String =
        String.format(Locale.ROOT, "%.3f", value).trimEnd('0').trimEnd('.')
}

@Composable
fun NumberStepper(
    label: String,
    value: String,
    onValueChange: (String) -> Unit,
    range: NumberRange,
    modifier: Modifier = Modifier,
    unit: String? = null,
) {
    val number = value.toDoubleOrNull()
    OutlinedTextField(
        value = value,
        onValueChange = { if (range.accepts(it)) onValueChange(it) },
        label = { Text(label) },
        singleLine = true,
        keyboardOptions = KeyboardOptions(
            keyboardType = if (range.decimals) KeyboardType.Decimal else KeyboardType.Number,
        ),
        leadingIcon = {
            IconAction(
                LoomIcons.Minus,
                "Less $label",
                { onValueChange(range.stepped(value, -1)) },
                enabled = number == null || number > range.min,
                size = 36.dp,
                iconSize = 18.dp,
            )
        },
        trailingIcon = {
            IconAction(
                LoomIcons.Plus,
                "More $label",
                { onValueChange(range.stepped(value, 1)) },
                enabled = number == null || range.max == null || number < range.max,
                size = 36.dp,
                iconSize = 18.dp,
            )
        },
        suffix = unit?.let { { Text(it) } },
        supportingText = range.max?.let { max ->
            { Text("At most ${range.format(max)}" + unit?.let { " $it" }.orEmpty()) }
        },
        modifier = modifier.onFocusChanged { state ->
            val typed = value.toDoubleOrNull()
            if (!state.isFocused && typed != null) {
                val clamped = range.format(range.clamp(typed))
                if (clamped != value) onValueChange(clamped)
            }
        },
    )
}
