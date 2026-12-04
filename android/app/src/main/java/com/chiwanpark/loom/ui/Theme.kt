package com.chiwanpark.loom.ui

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Typography
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.runtime.remember
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.isSpecified
import androidx.compose.ui.unit.dp
import com.chiwanpark.loom.Settings

/**
 * Material 3 in the colors of the user's wallpaper with Loom's accents, with
 * text `textScale` times the system's text size and text in blocks
 * `blockScale` times that, in the fonts with these ids, and with the fallback
 * fonts for what the fonts lack.
 */
@Composable
fun LoomTheme(
    textScale: Float = 1f,
    blockScale: Float = 1f,
    textFont: String = Settings.DEFAULT_TEXT_FONT,
    codeFont: String = Settings.DEFAULT_CODE_FONT,
    textFallback: String = Settings.DEFAULT_FALLBACK_FONT,
    codeFallback: String = Settings.DEFAULT_FALLBACK_FONT,
    content: @Composable () -> Unit,
) {
    val context = LocalContext.current
    val dark = isSystemInDarkTheme()
    val colors = if (dark) {
        dynamicDarkColorScheme(context)
    } else {
        dynamicLightColorScheme(context)
    }
    val density = LocalDensity.current
    val app = context.applicationContext
    val catalog = remember(app) { FontCatalog.get(app) }
    val textFamily = rememberFallbackFamily(
        app,
        LoomFonts.textFont(textFont, catalog),
        LoomFonts.fallbackFont(textFallback, catalog),
        "sans-serif",
    )
    val codeFamily = rememberFallbackFamily(
        app,
        LoomFonts.codeFont(codeFont, catalog),
        LoomFonts.fallbackFont(codeFallback, catalog),
        "monospace",
    )
    val typography = remember(textFamily) { Typography().withFontFamily(textFamily) }
    CompositionLocalProvider(
        LocalDensity provides Density(density.density, density.fontScale * textScale),
        LocalCodeFont provides (codeFamily ?: FontFamily.Monospace),
        LocalBlockScale provides blockScale,
        LocalLoomPalette provides if (dark) LoomPalette.Dark else LoomPalette.Light,
    ) {
        MaterialTheme(colorScheme = colors, typography = typography, content = content)
    }
}

/** How much larger or smaller text in blocks is than the app's other text. */
val LocalBlockScale = staticCompositionLocalOf { 1f }

/**
 * `style` for the text in a block, such as a tool call's output or an
 * answer's reasoning: its size and line height scaled as the user set.
 */
@Composable
@ReadOnlyComposable
fun blockStyle(style: TextStyle): TextStyle {
    val scale = LocalBlockScale.current
    if (scale == 1f) return style
    return style.copy(
        fontSize = if (style.fontSize.isSpecified) style.fontSize * scale else style.fontSize,
        lineHeight = if (style.lineHeight.isSpecified) style.lineHeight * scale else style.lineHeight,
    )
}

/**
 * Colors that Material 3 has no role for, from Loom's logo: work in progress
 * (`accent`), something that waits for the user (`attention`), and success.
 * Each has a container color for the background of a card and a content
 * color for text on it.
 */
class LoomPalette(
    val accent: Color,
    val onAccent: Color,
    val accentContainer: Color,
    val onAccentContainer: Color,
    val attention: Color,
    val attentionContainer: Color,
    val onAttentionContainer: Color,
    val success: Color,
    val hunk: Color,
) {
    companion object {
        val Light = LoomPalette(
            accent = Color(0xFF1C7D66),
            onAccent = Color.White,
            accentContainer = Color(0xFFCDEFE5),
            onAccentContainer = Color(0xFF0B3A2F),
            attention = Color(0xFF8F5B00),
            attentionContainer = Color(0xFFFCEBC4),
            onAttentionContainer = Color(0xFF3D2700),
            success = Color(0xFF1E8E3E),
            hunk = Color(0xFF007B83),
        )
        val Dark = LoomPalette(
            accent = Color(0xFF5CCBA9),
            onAccent = Color(0xFF00382B),
            accentContainer = Color(0xFF16473B),
            onAccentContainer = Color(0xFFCDEFE5),
            attention = Color(0xFFEDB443),
            attentionContainer = Color(0xFF4A3500),
            onAttentionContainer = Color(0xFFFCE3AE),
            success = Color(0xFF81C995),
            hunk = Color(0xFF78D9EC),
        )
    }
}

val LocalLoomPalette = staticCompositionLocalOf { LoomPalette.Light }

object LoomColors {
    val accent: Color
        @Composable @ReadOnlyComposable get() = LocalLoomPalette.current.accent
    val onAccent: Color
        @Composable @ReadOnlyComposable get() = LocalLoomPalette.current.onAccent
    val accentContainer: Color
        @Composable @ReadOnlyComposable get() = LocalLoomPalette.current.accentContainer
    val onAccentContainer: Color
        @Composable @ReadOnlyComposable get() = LocalLoomPalette.current.onAccentContainer
    val attention: Color
        @Composable @ReadOnlyComposable get() = LocalLoomPalette.current.attention
    val attentionContainer: Color
        @Composable @ReadOnlyComposable get() = LocalLoomPalette.current.attentionContainer
    val onAttentionContainer: Color
        @Composable @ReadOnlyComposable get() = LocalLoomPalette.current.onAttentionContainer
    val success: Color
        @Composable @ReadOnlyComposable get() = LocalLoomPalette.current.success
    val warning: Color
        @Composable @ReadOnlyComposable get() = LocalLoomPalette.current.attention
    val hunk: Color
        @Composable @ReadOnlyComposable get() = LocalLoomPalette.current.hunk
}

object LoomShapes {
    val small = RoundedCornerShape(8.dp)
    val medium = RoundedCornerShape(12.dp)
    val large = RoundedCornerShape(20.dp)
    val pill = RoundedCornerShape(percent = 50)
}

object LoomSpacing {
    val edge = 16.dp
    val sheetEdge = 20.dp
    val chatEdge = 8.dp
    val inset = 12.dp
}

/** A host's `#rrggbb` color, or null when it has none. */
fun hostColor(hex: String?): Color? =
    hex?.let { runCatching { Color(android.graphics.Color.parseColor(it)) }.getOrNull() }
