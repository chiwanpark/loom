package com.chiwanpark.loom.ui

import android.graphics.Bitmap
import android.util.LruCache
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Image
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.dp
import com.chiwanpark.loom.core.DiagramStyle
import com.chiwanpark.loom.core.drawDiagram
import com.chiwanpark.loom.userMessage
import java.nio.ByteBuffer
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.intellij.markdown.MarkdownTokenTypes
import org.intellij.markdown.ast.ASTNode
import org.intellij.markdown.ast.findChildOfType
import org.intellij.markdown.ast.getTextInNode

private const val MAX_CACHED_BYTES = 64 * 1024 * 1024
private const val FAILED_BYTES = 1024
private const val MIN_SCALE = 0.6f

private val LightSeries = listOf(
    0xFF0969DAu, 0xFF1A7F37u, 0xFF9A6700u, 0xFF8250DFu, 0xFF1B7C83u, 0xFFCF222Eu,
)
private val DarkSeries = listOf(
    0xFF58A6FFu, 0xFF3FB950u, 0xFFD29922u, 0xFFBC8CFFu, 0xFF39C5CFu, 0xFFFF7B72u,
)

sealed interface Diagram {
    class Ready(val image: ImageBitmap, val naturalWidth: Float) : Diagram

    class Failed(val reason: String) : Diagram
}

private data class DiagramKey(val code: String, val style: DiagramStyle, val scale: Float)

private object Diagrams {
    private val cache = object : LruCache<DiagramKey, Diagram>(MAX_CACHED_BYTES) {
        override fun sizeOf(key: DiagramKey, value: Diagram): Int = when (value) {
            is Diagram.Ready -> value.image.width * value.image.height * 4
            is Diagram.Failed -> FAILED_BYTES
        }
    }

    fun cached(key: DiagramKey): Diagram? = cache.get(key)

    suspend fun draw(key: DiagramKey): Diagram = withContext(Dispatchers.Default) {
        cached(key) ?: runCatching { render(key) }
            .getOrElse { Diagram.Failed(it.userMessage()) }
            .also { cache.put(key, it) }
    }

    private fun render(key: DiagramKey): Diagram {
        val drawn = drawDiagram(key.code, key.style, key.scale)
        val bitmap = Bitmap.createBitmap(drawn.width.toInt(), drawn.height.toInt(), Bitmap.Config.ARGB_8888)
        bitmap.copyPixelsFromBuffer(ByteBuffer.wrap(drawn.pixels))
        return Diagram.Ready(bitmap.asImageBitmap(), drawn.naturalWidth)
    }
}

fun isMermaidDiagram(content: String, fence: ASTNode): Boolean {
    val language = fence.findChildOfType(MarkdownTokenTypes.FENCE_LANG)?.getTextInNode(content) ?: return false
    return language.trim().split(' ').first().equals("mermaid", ignoreCase = true) &&
        fence.findChildOfType(MarkdownTokenTypes.CODE_FENCE_END) != null
}

@Composable
fun MermaidDiagram(code: String, source: @Composable () -> Unit) {
    val style = diagramStyle()
    val density = LocalDensity.current
    val scale = density.density * density.fontScale
    val key = remember(code, style, scale) { DiagramKey(code, style, scale) }
    val diagram by produceState(Diagrams.cached(key), key) { value = Diagrams.draw(key) }
    DiagramContent(code, diagram, source)
}

@Composable
internal fun DiagramContent(code: String, diagram: Diagram?, source: @Composable () -> Unit) {
    when (diagram) {
        null -> source()
        is Diagram.Ready -> DiagramCard(code, diagram)
        is Diagram.Failed -> Column(Modifier.fillMaxWidth()) {
            source()
            Text(
                "This diagram cannot be drawn: ${diagram.reason}",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

@Composable
private fun DiagramCard(code: String, diagram: Diagram.Ready) {
    val image = diagram.image
    Surface(
        modifier = Modifier.fillMaxWidth().padding(vertical = 8.dp),
        shape = LoomShapes.small,
        border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant),
        color = MaterialTheme.colorScheme.surface,
    ) {
        Column {
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
                CopyButton(code, "Copy diagram source")
            }
            BoxWithConstraints(
                Modifier.fillMaxWidth().padding(start = 8.dp, end = 8.dp, bottom = 8.dp),
                contentAlignment = Alignment.Center,
            ) {
                val natural = with(LocalDensity.current) { diagram.naturalWidth.toDp() }
                val width = maxOf(minOf(natural, maxWidth), natural * MIN_SCALE)
                Box(Modifier.horizontalScroll(rememberScrollState())) {
                    Image(
                        image,
                        contentDescription = "Diagram",
                        contentScale = ContentScale.FillBounds,
                        modifier = Modifier.width(width).aspectRatio(image.width.toFloat() / image.height),
                    )
                }
            }
        }
    }
}

@Composable
private fun diagramStyle(): DiagramStyle {
    val dark = isSystemInDarkTheme()
    val colors = MaterialTheme.colorScheme
    val palette = LocalLoomPalette.current
    return remember(dark, colors, palette) {
        DiagramStyle(
            dark = dark,
            canvas = colors.surface.argb(),
            node = colors.surfaceContainerHighest.argb(),
            container = colors.surfaceContainerLow.argb(),
            border = colors.outline.argb(),
            line = colors.onSurfaceVariant.argb(),
            text = colors.onSurface.argb(),
            accent = colors.primary.argb(),
            warning = palette.attention.argb(),
            danger = colors.error.argb(),
            series = if (dark) DarkSeries else LightSeries,
        )
    }
}

private fun Color.argb(): UInt = toArgb().toUInt()
