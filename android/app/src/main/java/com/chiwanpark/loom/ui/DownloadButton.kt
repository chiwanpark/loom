package com.chiwanpark.loom.ui

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.webkit.MimeTypeMap
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.chiwanpark.loom.AgentLink
import com.chiwanpark.loom.LoomApplication

private const val ANY_FILE = "application/octet-stream"

private class CreateFile : ActivityResultContracts.CreateDocument(ANY_FILE) {
    override fun createIntent(context: Context, input: String): Intent {
        val extension = input.substringAfterLast('.', "").lowercase()
        val type = MimeTypeMap.getSingleton().getMimeTypeFromExtension(extension) ?: ANY_FILE
        return super.createIntent(context, input).setType(type)
    }
}

@Composable
fun rememberDownload(app: LoomApplication, link: AgentLink): (String) -> Unit {
    var pending by rememberSaveable { mutableStateOf<String?>(null) }
    val pickTarget = rememberLauncherForActivityResult(remember { CreateFile() }) { target: Uri? ->
        val path = pending
        pending = null
        if (target != null && path != null) app.downloads.start(link, path, target)
    }
    return { path ->
        pending = path
        pickTarget.launch(path.substringAfterLast('/'))
    }
}

@Composable
fun DownloadButton(running: Boolean, onDownload: () -> Unit, onCancel: () -> Unit, iconSize: Dp = 24.dp) {
    IconButton(onClick = if (running) onCancel else onDownload) {
        if (running) {
            SpinningIcon("Cancel the download", size = iconSize, tint = MaterialTheme.colorScheme.primary)
        } else {
            LoomIcon(LoomIcons.Download, "Download", size = iconSize)
        }
    }
}

@Composable
fun DownloadAction(app: LoomApplication, link: AgentLink, path: String) {
    val download = rememberDownload(app, link)
    DownloadButton(
        running = app.downloads.running(link, path),
        onDownload = { download(path) },
        onCancel = { app.downloads.cancel(link, path) },
    )
}
