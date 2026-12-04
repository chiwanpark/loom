package com.chiwanpark.loom.ui.components

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.chiwanpark.loom.ui.LoomColors
import com.chiwanpark.loom.ui.LoomIcon
import com.chiwanpark.loom.ui.LoomShapes

enum class ButtonStyle { Primary, Accent, Tonal, Attention, Danger, Outline, Plain }

@Immutable
data class ButtonColors(val container: Color, val content: Color, val border: Color? = null)

@Composable
fun buttonColors(style: ButtonStyle, enabled: Boolean = true): ButtonColors {
    val scheme = MaterialTheme.colorScheme
    if (!enabled) {
        val content = scheme.onSurface.copy(alpha = 0.38f)
        return when (style) {
            ButtonStyle.Outline -> ButtonColors(Color.Transparent, content, scheme.onSurface.copy(alpha = 0.12f))
            ButtonStyle.Plain -> ButtonColors(Color.Transparent, content)
            else -> ButtonColors(scheme.onSurface.copy(alpha = 0.10f), content)
        }
    }
    return when (style) {
        ButtonStyle.Primary -> ButtonColors(scheme.primary, scheme.onPrimary)
        ButtonStyle.Accent -> ButtonColors(LoomColors.accent, LoomColors.onAccent)
        ButtonStyle.Tonal -> ButtonColors(scheme.secondaryContainer, scheme.onSecondaryContainer)
        ButtonStyle.Attention -> ButtonColors(LoomColors.attention, scheme.surface)
        ButtonStyle.Danger -> ButtonColors(scheme.errorContainer, scheme.onErrorContainer)
        ButtonStyle.Outline -> ButtonColors(Color.Transparent, scheme.onSurface, scheme.outlineVariant)
        ButtonStyle.Plain -> ButtonColors(Color.Transparent, scheme.onSurfaceVariant)
    }
}

enum class ButtonSize(val height: Dp, val iconSize: Dp, val padding: Dp) {
    Small(32.dp, 16.dp, 12.dp),
    Medium(40.dp, 18.dp, 16.dp),
    Large(48.dp, 20.dp, 20.dp),
}

@Composable
fun LoomButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    icon: Int? = null,
    style: ButtonStyle = ButtonStyle.Primary,
    size: ButtonSize = ButtonSize.Medium,
    enabled: Boolean = true,
    haptic: HapticFeedbackType? = null,
) {
    val colors = buttonColors(style, enabled)
    val haptics = LocalHapticFeedback.current
    Surface(
        onClick = {
            haptic?.let(haptics::performHapticFeedback)
            onClick()
        },
        modifier = modifier.heightIn(min = size.height).semantics { role = Role.Button },
        enabled = enabled,
        shape = LoomShapes.pill,
        color = colors.container,
        contentColor = colors.content,
        border = colors.border?.let { BorderStroke(1.dp, it) },
    ) {
        Row(
            Modifier.padding(
                PaddingValues(start = if (icon != null) size.padding - 4.dp else size.padding, end = size.padding),
            ),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp, Alignment.CenterHorizontally),
        ) {
            if (icon != null) LoomIcon(icon, null, size = size.iconSize)
            Text(
                text,
                style = if (size == ButtonSize.Small) {
                    MaterialTheme.typography.labelMedium
                } else {
                    MaterialTheme.typography.labelLarge
                },
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

@Composable
fun IconAction(
    icon: Int,
    description: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    style: ButtonStyle = ButtonStyle.Plain,
    size: Dp = 40.dp,
    iconSize: Dp = 20.dp,
    enabled: Boolean = true,
    haptic: HapticFeedbackType? = null,
    onLongClick: (() -> Unit)? = null,
    longClickLabel: String? = null,
    tint: Color? = null,
) {
    val colors = buttonColors(style, enabled).let { base ->
        if (tint != null && enabled) base.copy(content = tint) else base
    }
    val haptics = LocalHapticFeedback.current
    if (onLongClick != null) {
        val border = colors.border
        Box(
            modifier
                .size(size)
                .clip(LoomShapes.pill)
                .background(colors.container)
                .then(if (border != null) Modifier.border(1.dp, border, LoomShapes.pill) else Modifier)
                .combinedClickable(
                    enabled = enabled,
                    role = Role.Button,
                    onLongClickLabel = longClickLabel,
                    onLongClick = {
                        haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                        onLongClick()
                    },
                    onClick = {
                        haptic?.let(haptics::performHapticFeedback)
                        onClick()
                    },
                )
                .semantics { contentDescription = description },
            contentAlignment = Alignment.Center,
        ) {
            LoomIcon(icon, null, size = iconSize, tint = colors.content)
        }
        return
    }
    Surface(
        onClick = {
            haptic?.let(haptics::performHapticFeedback)
            onClick()
        },
        modifier = modifier.size(size).semantics {
            role = Role.Button
            contentDescription = description
        },
        enabled = enabled,
        shape = LoomShapes.pill,
        color = colors.container,
        contentColor = colors.content,
        border = colors.border?.let { BorderStroke(1.dp, it) },
    ) {
        Box(contentAlignment = Alignment.Center) { LoomIcon(icon, null, size = iconSize) }
    }
}
