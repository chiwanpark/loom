package com.chiwanpark.loom.ui

import org.intellij.markdown.flavours.gfm.GFMFlavourDescriptor
import org.intellij.markdown.parser.CancellationToken
import org.intellij.markdown.parser.MarkdownParser
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class DiagramTest {
    private fun isDiagram(text: String): Boolean {
        val parser = MarkdownParser(GFMFlavourDescriptor(), cancellationToken = CancellationToken.NonCancellable)
        val root = parser.buildMarkdownTreeFromString(text as CharSequence)
        return isMermaidDiagram(text, root.children.first())
    }

    @Test
    fun onlyClosedMermaidFencesAreDiagrams() {
        assertTrue(isDiagram("```mermaid\nflowchart LR\n```"))
        assertTrue(isDiagram("~~~~Mermaid\nflowchart LR\n~~~~\n"))
        assertFalse(isDiagram("```mermaid"))
        assertFalse(isDiagram("```mermaid\nflowchart LR"))
        assertFalse(isDiagram("````mermaid\nflowchart LR\n```"))
        assertFalse(isDiagram("```rust\nfn main() {}\n```"))
        assertFalse(isDiagram("```\nflowchart LR\n```"))
    }
}
