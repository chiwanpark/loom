package com.chiwanpark.loom.ui

import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.waitForUpOrCancellation
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.chiwanpark.loom.core.KeyModifiers
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

enum class Sticky {
    OFF,
    ONCE,
    LOCKED,
    ;

    fun tapped(): Sticky = when (this) {
        OFF -> ONCE
        ONCE -> LOCKED
        LOCKED -> OFF
    }

    fun used(): Sticky = if (this == ONCE) OFF else this

    val on: Boolean get() = this != OFF
}

data class StickyModifiers(val ctrl: Sticky = Sticky.OFF, val alt: Sticky = Sticky.OFF) {
    val keys: KeyModifiers get() = KeyModifiers(ctrl = ctrl.on, alt = alt.on, shift = false)

    fun used(): StickyModifiers = StickyModifiers(ctrl.used(), alt.used())
}

private const val REPEAT_DELAY_MS = 400L
private const val REPEAT_INTERVAL_MS = 50L

@Composable
fun StickyKey(label: String, state: Sticky, onClick: () -> Unit) {
    val description = when (state) {
        Sticky.OFF -> "Off"
        Sticky.ONCE -> "On for the next key"
        Sticky.LOCKED -> "Locked"
    }
    ExtraKey(label, sticky = state, stateDescription = description, onClick = onClick)
}

@Composable
fun ExtraKey(
    label: String,
    description: String? = null,
    sticky: Sticky = Sticky.OFF,
    stateDescription: String? = null,
    repeat: Boolean = false,
    onClick: () -> Unit,
) {
    val haptics = LocalHapticFeedback.current
    val action by rememberUpdatedState(onClick)
    var pressed by remember { mutableStateOf(false) }
    val scheme = MaterialTheme.colorScheme
    val container = when {
        sticky == Sticky.LOCKED -> scheme.primary
        sticky == Sticky.ONCE -> scheme.secondaryContainer
        pressed -> scheme.surfaceVariant
        else -> scheme.surfaceContainerHighest
    }
    val content = when (sticky) {
        Sticky.LOCKED -> scheme.onPrimary
        Sticky.ONCE -> scheme.onSecondaryContainer
        Sticky.OFF -> scheme.onSurface
    }
    val semantics = Modifier.semantics(mergeDescendants = true) {
        role = Role.Button
        if (description != null) contentDescription = description
        if (stateDescription != null) this.stateDescription = stateDescription
    }
    val body: @Composable () -> Unit = {
        Box(contentAlignment = Alignment.Center, modifier = Modifier.padding(horizontal = 10.dp)) {
            Text(
                label,
                fontFamily = LoomFonts.code,
                fontWeight = if (sticky.on) FontWeight.Bold else FontWeight.Normal,
                style = MaterialTheme.typography.labelLarge,
            )
        }
    }
    val size = Modifier.height(40.dp).widthIn(min = 40.dp)
    if (!repeat) {
        Surface(
            onClick = {
                haptics.performHapticFeedback(HapticFeedbackType.KeyboardTap)
                action()
            },
            shape = LoomShapes.small,
            color = container,
            contentColor = content,
            modifier = size.then(semantics),
            content = body,
        )
        return
    }
    Surface(
        shape = LoomShapes.small,
        color = container,
        contentColor = content,
        modifier = size
            .clip(LoomShapes.small)
            .then(semantics)
            .semantics {
                onClick {
                    action()
                    true
                }
            }
            .pointerInput(Unit) {
                coroutineScope {
                    awaitEachGesture {
                        awaitFirstDown()
                        pressed = true
                        var repeated = false
                        val repeating = launch {
                            delay(REPEAT_DELAY_MS)
                            repeated = true
                            haptics.performHapticFeedback(HapticFeedbackType.KeyboardTap)
                            while (true) {
                                action()
                                delay(REPEAT_INTERVAL_MS)
                            }
                        }
                        val up = waitForUpOrCancellation()
                        repeating.cancel()
                        pressed = false
                        if (up != null && !repeated) {
                            haptics.performHapticFeedback(HapticFeedbackType.KeyboardTap)
                            action()
                        }
                    }
                }
            },
        content = body,
    )
}
