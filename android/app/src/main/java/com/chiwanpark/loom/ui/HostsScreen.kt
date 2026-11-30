package com.chiwanpark.loom.ui

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.os.Build
import android.provider.Settings
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.FloatingActionButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.chiwanpark.loom.LinkState
import com.chiwanpark.loom.LoomApplication
import com.chiwanpark.loom.Screen
import com.chiwanpark.loom.core.Host
import com.chiwanpark.loom.core.HostColor
import com.chiwanpark.loom.core.Loom
import com.chiwanpark.loom.core.OracleHost
import com.chiwanpark.loom.userMessage
import com.google.mlkit.vision.barcode.common.Barcode
import com.google.mlkit.vision.codescanner.GmsBarcodeScannerOptions
import com.google.mlkit.vision.codescanner.GmsBarcodeScanning
import kotlinx.coroutines.launch

/** The paired oracles. */
@Composable
fun HostsScreen(app: LoomApplication, loom: Loom) {
    var hosts by remember { mutableStateOf(loom.hosts()) }
    var showKey by remember { mutableStateOf(false) }
    var menu by remember { mutableStateOf(false) }
    var renaming by remember { mutableStateOf<Host?>(null) }
    var removing by remember { mutableStateOf<Host?>(null) }
    var coloring by remember { mutableStateOf<Pair<Host, String>?>(null) }
    val snackbar = remember { SnackbarHostState() }
    val scope = rememberCoroutineScope()

    Scaffold(
        topBar = {
            LoomTopBar("Oracles", onBack = { app.navigator.pop() }) {
                IconButton(onClick = { menu = true }) { LoomIcon(LoomIcons.More, "More") }
                DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                    val close = { menu = false }
                    MenuEntry("This device's key", LoomIcons.KeyRound, close) { showKey = true }
                }
            }
        },
        floatingActionButton = {
            FloatingActionButton(onClick = { app.navigator.push(Screen.Pair()) }) {
                LoomIcon(LoomIcons.Plus, "Pair with an oracle")
            }
        },
        snackbarHost = { LoomSnackbarHost(snackbar) },
    ) { padding ->
        if (hosts.isEmpty()) {
            Box(Modifier.fillMaxSize().padding(padding).padding(32.dp), contentAlignment = Alignment.Center) {
                Text(
                    "No oracles yet. Make a pairing link on the Devices page of the desktop client " +
                        "(or run `loom-oracle pair` on the oracle for the first device), then pair with the QR code or link.",
                    style = MaterialTheme.typography.bodyLarge,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        } else {
            LazyColumn(Modifier.fillMaxSize().padding(padding)) {
                items(hosts, key = { it.name }) { host ->
                    val oracle = app.oracles.get(loom, host.name)
                    HostRow(
                        host,
                        state = oracle.state,
                        onRefresh = oracle::retryNow,
                        onRename = { renaming = host },
                        onRemove = { removing = host },
                    )
                    HorizontalDivider()
                    oracle.lists?.hosts?.forEach { machine ->
                        MachineRow(
                            machine,
                            color = hostColor(host.hostColors[machine.name]),
                            onColor = { coloring = host to machine.name },
                        )
                        HorizontalDivider()
                    }
                }
            }
        }
    }

    if (showKey) DeviceKeyDialog(loom.deviceKey()) { showKey = false }
    renaming?.let { host ->
        TextInputDialog(
            title = "Rename host",
            initial = host.name,
            label = "Name",
            confirm = "Rename",
            onConfirm = { name ->
                scope.attempt(snackbar) {
                    loom.renameHost(host.name, name)
                    app.links.forget(host.name)
                    app.navigator.leaveHost(host.name)
                    hosts = loom.hosts()
                    app.directory.refresh(loom)
                }
            },
            onDismiss = { renaming = null },
        )
    }
    coloring?.let { (oracle, machine) ->
        HostColorDialog(
            host = machine,
            current = oracle.hostColors[machine],
            palette = loom.hostPalette(),
            onPick = { color ->
                coloring = null
                scope.attempt(snackbar) {
                    loom.setHostColor(oracle.name, machine, color)
                    hosts = loom.hosts()
                    app.directory.refresh(loom)
                }
            },
            onDismiss = { coloring = null },
        )
    }
    removing?.let { host ->
        ConfirmDialog(
            title = "Remove ${host.name}?",
            text = "This device forgets the oracle. The oracle still lists it until you remove it " +
                "on the Devices page of the oracle settings in the desktop client.",
            confirm = "Remove",
            onConfirm = {
                scope.attempt(snackbar) {
                    loom.removeHost(host.name)
                    app.links.forget(host.name)
                    app.navigator.leaveHost(host.name)
                    hosts = loom.hosts()
                    app.directory.refresh(loom)
                }
            },
            onDismiss = { removing = null },
        )
    }
}

@Composable
private fun HostRow(
    host: Host,
    state: LinkState,
    onRefresh: () -> Unit,
    onRename: () -> Unit,
    onRemove: () -> Unit,
) {
    var menu by remember { mutableStateOf(false) }
    val status = when (state) {
        LinkState.Connected -> "connected"
        LinkState.Connecting -> "connecting…"
        is LinkState.Down -> state.message
    }
    CompactListItem(
        modifier = Modifier.clickable { menu = true },
        leadingContent = { LoomIcon(LoomIcons.Cloud, null, size = 20.dp) },
        headlineContent = { Text(host.name) },
        supportingContent = {
            Text(
                host.relayUrl.substringAfter("://") + " · " + status,
                color = if (state is LinkState.Down) {
                    MaterialTheme.colorScheme.error
                } else {
                    MaterialTheme.colorScheme.onSurfaceVariant
                },
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
        },
        trailingContent = {
            Box {
                IconButton(onClick = { menu = true }) { LoomIcon(LoomIcons.More, "More") }
                DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                    val close = { menu = false }
                    MenuEntry("Refresh", LoomIcons.Refresh, close, onRefresh)
                    MenuEntry("Rename", LoomIcons.Pencil, close, onRename)
                    MenuEntry("Remove", LoomIcons.Trash, close, onRemove)
                }
            }
        },
    )
}

@Composable
private fun MachineRow(host: OracleHost, color: Color?, onColor: () -> Unit) {
    val status = if (host.connected) {
        "connected · ${host.codespaces} codespace" + if (host.codespaces == 1u) "" else "s"
    } else {
        "offline"
    }
    CompactListItem(
        modifier = Modifier.clickable(onClick = onColor).padding(start = 24.dp),
        leadingContent = { ColorDot(color) },
        headlineContent = {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                LoomIcon(LoomIcons.Server, null, size = 16.dp)
                Text(host.name, color = color ?: Color.Unspecified)
            }
        },
        supportingContent = { Text(status) },
        trailingContent = {
            IconButton(onClick = onColor) { LoomIcon(LoomIcons.Palette, "Color of ${host.name}") }
        },
    )
}

/** A host's color as a dot; a host without one has an outline. */
@Composable
private fun ColorDot(color: Color?) {
    val shape = CircleShape
    val modifier = Modifier.size(16.dp).clip(shape)
    if (color != null) {
        Box(modifier.background(color))
    } else {
        Box(modifier.border(1.5.dp, MaterialTheme.colorScheme.outline, shape))
    }
}

/** Asks for the color that marks the host's codespaces on the start screen. */
@Composable
private fun HostColorDialog(
    host: String,
    current: String?,
    palette: List<HostColor>,
    onPick: (String?) -> Unit,
    onDismiss: () -> Unit,
) {
    val selected = hostColor(current)
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Color of $host") },
        text = {
            Column {
                Text(
                    "The start screen shows the host's name in this color in each codespace of the host.",
                    style = MaterialTheme.typography.bodyMedium,
                    modifier = Modifier.padding(bottom = 8.dp),
                )
                palette.forEach { choice ->
                    val color = hostColor(choice.color)
                    ColorChoice(choice.name, color, selected = color != null && color == selected) {
                        onPick(choice.color)
                    }
                }
                ColorChoice("None", null, selected = selected == null) { onPick(null) }
            }
        },
        confirmButton = {},
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}

@Composable
private fun ColorChoice(name: String, color: Color?, selected: Boolean, onClick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().clickable(onClick = onClick).padding(horizontal = 4.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        ColorDot(color)
        Text(name, style = MaterialTheme.typography.bodyLarge, modifier = Modifier.weight(1f))
        if (selected) {
            LoomIcon(LoomIcons.Check, "Selected", size = 20.dp, tint = MaterialTheme.colorScheme.primary)
        }
    }
}

@Composable
private fun DeviceKeyDialog(key: String, onDismiss: () -> Unit) {
    val context = LocalContext.current
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("This device's key") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Text("The Devices page of the oracle settings lists this device by its key.")
                SelectionContainer {
                    Text(key, fontFamily = LoomFonts.code)
                }
            }
        },
        confirmButton = { TextButton(onClick = onDismiss) { Text("Done") } },
        dismissButton = {
            TextButton(onClick = { copy(context, "Loom device key", key) }) { Text("Copy") }
        },
    )
}

/** Pairing with an oracle by a pairing link, scanned or pasted. */
@Composable
fun PairScreen(app: LoomApplication, loom: Loom, initialLink: String) {
    val context = LocalContext.current
    var link by remember { mutableStateOf(initialLink) }
    var name by remember { mutableStateOf("") }
    var label by remember { mutableStateOf(defaultLabel(context)) }
    var pairing by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()

    Scaffold(topBar = { LoomTopBar("Pair with an oracle", onBack = { app.navigator.pop() }) }) { padding ->
        Column(
            Modifier
                .fillMaxSize()
                .padding(padding)
                .imePadding()
                .verticalScroll(rememberScrollState())
                .padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            Text(
                "Make a pairing link on the Devices page of the desktop client, or run `loom-oracle pair` on the oracle for the first device. " +
                    "Scan the QR code, or paste its loom:// link. The link works once, for 10 minutes.",
                style = MaterialTheme.typography.bodyMedium,
            )
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Button(onClick = {
                    scan(context, onResult = { link = it }, onError = { error = it })
                }) { Text("Scan QR code") }
                OutlinedButton(onClick = { paste(context)?.let { link = it.trim() } }) { Text("Paste link") }
            }
            OutlinedTextField(
                value = link,
                onValueChange = { link = it },
                label = { Text("Pairing link") },
                modifier = Modifier.fillMaxWidth(),
                minLines = 2,
            )
            OutlinedTextField(
                value = name,
                onValueChange = { name = it },
                label = { Text("Name for the host") },
                placeholder = { Text("such as devbox") },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )
            OutlinedTextField(
                value = label,
                onValueChange = { label = it },
                label = { Text("This device, as the host lists it") },
                supportingText = { Text("Letters, digits, '-', '_', '.', or '@'") },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )
            error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
            Button(
                enabled = !pairing && link.isNotBlank() && label.isNotBlank(),
                onClick = {
                    pairing = true
                    error = null
                    scope.launch {
                        try {
                            val host = loom.pair(link, label, name)
                            app.links.forget(host.name)
                            // The host forgot where this device's notifications go.
                            app.push.tellAgain()
                            app.navigator.home()
                            app.directory.refresh(loom)
                        } catch (e: Exception) {
                            if (e is kotlinx.coroutines.CancellationException) throw e
                            error = e.userMessage()
                        } finally {
                            pairing = false
                        }
                    }
                },
                modifier = Modifier.fillMaxWidth(),
            ) {
                if (pairing) {
                    CircularProgressIndicator(Modifier.padding(end = 8.dp), strokeWidth = 2.dp)
                }
                Text(if (pairing) "Pairing…" else "Pair")
            }
        }
    }
}

/** The phone's name with what labels allow, as in Galaxy-S23. */
private fun defaultLabel(context: Context): String {
    val name = Settings.Global.getString(context.contentResolver, Settings.Global.DEVICE_NAME)
        ?.takeIf { it.isNotBlank() } ?: Build.MODEL
    return name.trim()
        .replace(Regex("\\s+"), "-")
        .filter { it.isLetterOrDigit() || it in "-_.@" }
        .take(64)
        .ifEmpty { "phone" }
}

private fun scan(context: Context, onResult: (String) -> Unit, onError: (String) -> Unit) {
    val options = GmsBarcodeScannerOptions.Builder()
        .setBarcodeFormats(Barcode.FORMAT_QR_CODE)
        .build()
    GmsBarcodeScanning.getClient(context, options).startScan()
        .addOnSuccessListener { barcode -> barcode.rawValue?.let { onResult(it.trim()) } }
        .addOnFailureListener { e -> onError("Could not scan: ${e.userMessage()}") }
}

private fun paste(context: Context): String? {
    val clipboard = context.getSystemService(ClipboardManager::class.java)
    return clipboard.primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.coerceToText(context)?.toString()
}

fun copy(context: Context, label: String, text: String) {
    context.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText(label, text))
}
