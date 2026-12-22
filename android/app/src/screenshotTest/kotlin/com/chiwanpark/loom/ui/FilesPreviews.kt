package com.chiwanpark.loom.ui

import android.content.res.Configuration
import androidx.compose.foundation.layout.Column
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.ui.tooling.preview.Preview
import com.android.tools.screenshot.PreviewTest
import com.chiwanpark.loom.core.EntryKind
import com.chiwanpark.loom.core.FileEntry

private fun entry(name: String, kind: EntryKind, size: Long = 0, ignored: Boolean = false) = FileEntry(
    path = name,
    name = name,
    kind = kind,
    symlink = false,
    size = size.toULong(),
    ignored = ignored,
)

private val sampleEntries = listOf(
    entry("crates", EntryKind.DIRECTORY),
    entry("target", EntryKind.DIRECTORY, ignored = true),
    entry("Cargo.toml", EntryKind.FILE, 5_214),
    entry("loom-0.19.0-aarch64-unknown-linux-gnu.tar.gz", EntryKind.FILE, 48_234_496, ignored = true),
    entry("README.md", EntryKind.FILE, 812),
    entry("agent.sock", EntryKind.OTHER),
    TempEntry,
)

@Composable
private fun FileList() = Surface {
    Column {
        for (entry in sampleEntries) {
            EntryRow(
                entry,
                downloading = entry.name.endsWith(".tar.gz"),
                onDownload = {},
                onCancelDownload = {},
                onDelete = {},
                onOpen = {},
            )
            HorizontalDivider()
        }
    }
}

@PreviewTest
@Preview(name = "Files, light", widthDp = 392, showBackground = true)
@Composable
fun FilesLight() = PreviewTheme(dark = false) { FileList() }

@PreviewTest
@Preview(name = "Files, dark", widthDp = 392, showBackground = true, uiMode = Configuration.UI_MODE_NIGHT_YES)
@Composable
fun FilesDark() = PreviewTheme(dark = true) { FileList() }
