package com.chiwanpark.loom.ui

import android.content.res.Configuration
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Paint
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import com.android.tools.screenshot.PreviewTest
import com.mikepenz.markdown.m3.Markdown

private const val CODE = "flowchart LR\n  A[Read] --> B[Write]"

@Composable
private fun sample(boxes: Int): Diagram.Ready {
    val density = LocalDensity.current.density
    val colors = MaterialTheme.colorScheme
    val (width, height) = (boxes * 160 - 40) * density to 56 * density
    val bitmap = Bitmap.createBitmap(width.toInt(), height.toInt(), Bitmap.Config.ARGB_8888)
    val canvas = Canvas(bitmap)
    val fill = Paint().apply { color = colors.surfaceContainerHighest.toArgb() }
    val line = Paint().apply {
        color = colors.onSurfaceVariant.toArgb()
        strokeWidth = 2 * density
    }
    for (index in 0 until boxes) {
        val left = index * 160 * density
        if (index > 0) canvas.drawLine(left - 40 * density, height / 2, left, height / 2, line)
        canvas.drawRect(left, 0f, left + 120 * density, height, fill)
    }
    return Diagram.Ready(bitmap.asImageBitmap(), width)
}

@Composable
private fun Diagrams() {
    val source = @Composable { Markdown("```\n$CODE\n```", modifier = Modifier.fillMaxWidth()) }
    Column(Modifier.padding(8.dp)) {
        Text("Fits")
        DiagramContent(CODE, sample(2), source)
        Text("Shrinks")
        DiagramContent(CODE, sample(3), source)
        Text("Scrolls")
        DiagramContent(CODE, sample(7), source)
        Text("Not drawn yet")
        DiagramContent(CODE, null, source)
        Text("Cannot be drawn")
        DiagramContent(CODE, Diagram.Failed("Unterminated node label (missing `]`)"), source)
    }
}

@PreviewTest
@Preview(name = "Diagrams, light", widthDp = 392, heightDp = 860, showBackground = true)
@Composable
fun DiagramsLight() = PreviewTheme(dark = false) { Diagrams() }

@PreviewTest
@Preview(
    name = "Diagrams, dark",
    widthDp = 392,
    heightDp = 860,
    showBackground = true,
    uiMode = Configuration.UI_MODE_NIGHT_YES,
)
@Composable
fun DiagramsDark() = PreviewTheme(dark = true) { Diagrams() }
