package com.chiwanpark.loom.ui

import android.content.res.Configuration
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.tooling.preview.Preview
import com.android.tools.screenshot.PreviewTest
import com.chiwanpark.loom.core.NewCodespaceForm
import com.chiwanpark.loom.core.OracleModel
import com.chiwanpark.loom.core.OracleModels
import com.chiwanpark.loom.core.OraclePreset

private val sampleForm = NewCodespaceForm(
    environment = "loom",
    host = "devbox",
    hostDetail = "connected, 16 CPUs, 64 GiB",
    presets = listOf(OraclePreset("dev", listOf("anthropic: work"))),
    preset = "dev",
    cpus = 4u,
    memory = "8",
    maxCpus = 16u,
    maxMemory = 64uL,
)

private val sampleModels = OracleModels(
    models = listOf(OracleModel("anthropic/claude-opus-4-5", "Claude Opus 4.5 (anthropic, work)")),
    defaultModel = "anthropic/claude-opus-4-5",
    errors = emptyList(),
)

@Composable
private fun NewCodespace() {
    val draft = remember {
        NewCodespaceDraft(sampleForm).apply {
            model = sampleModels.defaultModel
            name = "fix-login"
        }
    }
    Column(Modifier.fillMaxSize()) {
        LoomTopBar("New codespace", subtitle = "loom on home", onBack = {})
        NewCodespaceFields(sampleForm, draft, sampleModels, creating = false, connected = true, onCreate = {})
    }
}

@PreviewTest
@Preview(name = "New codespace, light", widthDp = 392, heightDp = 1000, showBackground = true)
@Composable
fun NewCodespaceLight() = PreviewTheme(dark = false) { NewCodespace() }

@PreviewTest
@Preview(
    name = "New codespace, dark",
    widthDp = 392,
    heightDp = 1000,
    showBackground = true,
    uiMode = Configuration.UI_MODE_NIGHT_YES,
)
@Composable
fun NewCodespaceDark() = PreviewTheme(dark = true) { NewCodespace() }
