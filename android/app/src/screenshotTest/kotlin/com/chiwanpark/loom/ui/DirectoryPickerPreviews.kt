package com.chiwanpark.loom.ui

import android.content.res.Configuration
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import com.android.tools.screenshot.PreviewTest
import com.chiwanpark.loom.ui.components.SheetHandle

@Composable
private fun PickerOverScreen(
    title: String,
    description: String,
    path: String,
    atRoot: Boolean,
    directories: List<String>?,
    confirm: String,
    fields: (@Composable () -> Unit)? = null,
) {
    Box(Modifier.fillMaxSize()) {
        Column(Modifier.fillMaxSize()) {
            LoomTopBar("Fix the login form", subtitle = "loom / fix-login", onBack = {})
        }
        Box(Modifier.matchParentSize().background(Color.Black.copy(alpha = 0.32f)))
        Surface(
            modifier = Modifier.align(Alignment.BottomCenter).fillMaxWidth(),
            shape = RoundedCornerShape(topStart = 28.dp, topEnd = 28.dp),
            color = MaterialTheme.colorScheme.surfaceContainerLow,
        ) {
            Column(Modifier.padding(bottom = 12.dp)) {
                SheetHandle()
                DirectoryChoices(
                    title = title,
                    description = description,
                    path = path,
                    atRoot = atRoot,
                    directories = directories,
                    error = null,
                    confirm = confirm,
                    onOpen = {},
                    onUp = {},
                    onRetry = {},
                    onConfirm = {},
                    fields = fields,
                )
            }
        }
    }
}

@Composable
private fun NewSessionPicker() = PickerOverScreen(
    title = "New session",
    description = NEW_SESSION_DESCRIPTION,
    path = "/workspaces/loom",
    atRoot = false,
    directories = listOf("android", "crates", "doc", "scripts"),
    confirm = "Create",
    fields = { NewSessionFields("Fix the login form", {}, "fix-login", {}) },
)

@Composable
private fun ChangeDirectoryPicker() = PickerOverScreen(
    title = "Change the working directory",
    description = "The session works in this directory from its next turn.",
    path = "/workspaces/loom/crates",
    atRoot = false,
    directories = listOf("loom-agent", "loom-client", "loom-gui", "loom-mobile", "loom-oracle", "loom-proto"),
    confirm = "Change",
)

@PreviewTest
@Preview(name = "New session directory, light", widthDp = 392, heightDp = 860, showBackground = true)
@Composable
fun NewSessionDirectoryLight() = PreviewTheme(dark = false) { NewSessionPicker() }

@PreviewTest
@Preview(
    name = "New session directory, dark",
    widthDp = 392,
    heightDp = 860,
    showBackground = true,
    uiMode = Configuration.UI_MODE_NIGHT_YES,
)
@Composable
fun NewSessionDirectoryDark() = PreviewTheme(dark = true) { NewSessionPicker() }

@PreviewTest
@Preview(name = "Change directory, light", widthDp = 392, heightDp = 860, showBackground = true)
@Composable
fun ChangeDirectoryLight() = PreviewTheme(dark = false) { ChangeDirectoryPicker() }

@PreviewTest
@Preview(
    name = "Change directory, dark",
    widthDp = 392,
    heightDp = 860,
    showBackground = true,
    uiMode = Configuration.UI_MODE_NIGHT_YES,
)
@Composable
fun ChangeDirectoryDark() = PreviewTheme(dark = true) { ChangeDirectoryPicker() }
