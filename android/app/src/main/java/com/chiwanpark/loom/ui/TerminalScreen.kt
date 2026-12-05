package com.chiwanpark.loom.ui

import android.content.ClipData
import android.content.ClipboardManager
import android.graphics.Typeface
import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFontFamilyResolver
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import com.chiwanpark.loom.AgentLink
import com.chiwanpark.loom.LinkState
import com.chiwanpark.loom.LoomApplication
import com.chiwanpark.loom.TerminalTab
import com.chiwanpark.loom.core.KeyModifiers
import com.chiwanpark.loom.core.TerminalKey
import com.chiwanpark.loom.core.TerminalPlace
import com.chiwanpark.loom.core.TerminalSelectionEdge
import com.chiwanpark.loom.ui.components.ButtonSize
import com.chiwanpark.loom.ui.components.ButtonStyle
import com.chiwanpark.loom.ui.components.IconAction
import com.chiwanpark.loom.ui.components.LoomButton
import com.chiwanpark.loom.userMessage
import kotlinx.coroutines.launch

private val NO_MODIFIERS = KeyModifiers(ctrl = false, alt = false, shift = false)

/**
 * A terminal on the agent's host, running the agent's shell in its
 * workspace, with a row of keys the phone's keyboard lacks. `number` is the
 * terminal's number on the agent, also for one that another client (as the
 * desktop app) holds, which the app can take over; 0 opens a new terminal.
 * It is the content of a terminal tab; the codespace screen has its top bar.
 */
@Composable
fun TerminalScreen(
    app: LoomApplication,
    link: AgentLink,
    number: Int,
    snackbar: SnackbarHostState,
    onShow: (Int) -> Unit,
    onClosed: () -> Unit,
) {
    val scope = rememberCoroutineScope()
    val connected = link.state == LinkState.Connected
    var failed by remember { mutableStateOf<String?>(null) }
    var attempt by remember { mutableStateOf(0) }
    var taking by remember { mutableStateOf(false) }

    // Number 0 opens a terminal, then stands for it.
    LaunchedEffect(link, connected, number, attempt) {
        if (number != 0 || !connected) return@LaunchedEffect
        failed = null
        try {
            val tab = link.openTerminal(80, 24)
            onShow(tab.number)
        } catch (e: kotlinx.coroutines.CancellationException) {
            throw e
        } catch (e: Exception) {
            failed = e.userMessage()
        }
    }
    val tab = if (number == 0) null else link.terminal(number)
    val place = if (number == 0) null else link.place(number)
    fun show(target: Int) = onShow(target)
    fun newTerminal() = show(0)
    fun closed() = onClosed()

    // Moves a terminal here from the client that holds it, or from none, with the button over it.
    fun take(target: Int) {
        if (taking) return
        // The size of this screen's terminal is the best guess for the other one.
        val size = tab?.frame
        scope.launch {
            taking = true
            try {
                val taken = link.takeTerminal(target, size?.cols?.toInt() ?: 80, size?.rows?.toInt() ?: 24)
                if (taken.number != number) show(taken.number)
            } catch (e: kotlinx.coroutines.CancellationException) {
                throw e
            } catch (e: Exception) {
                snackbar.showSnackbar("Could not take the terminal over: ${e.userMessage()}")
            } finally {
                taking = false
            }
        }
    }

    Column(Modifier.fillMaxSize()) {
        when {
            number == 0 -> failed?.let { message ->
                CenteredMessage("Could not open a terminal: $message", error = true) {
                    TextButton(onClick = {
                        attempt++
                        if (!connected) link.retryNow()
                    }) { Text("Retry") }
                }
            } ?: Box(Modifier.fillMaxSize(), Alignment.Center) { CircularProgressIndicator() }
            tab == null && place != null -> CenteredMessage(awayMessage(place)) {
                if (taking) {
                    CircularProgressIndicator()
                } else {
                    LoomButton(awayAction(place), { take(number) }, enabled = connected, modifier = Modifier.padding(top = 12.dp))
                }
            }
            tab == null -> CenteredMessage("This terminal is closed.") {
                LoomButton("New terminal", ::newTerminal, icon = LoomIcons.Plus, modifier = Modifier.padding(top = 12.dp))
            }
            else -> key(tab.number) {
                TerminalBody(
                    app,
                    tab,
                    away = place?.takeIf { it != TerminalPlace.Here && !tab.ended },
                    taking = taking,
                    onTake = { take(number) },
                    onNew = ::newTerminal,
                    onClose = {
                        link.closeTerminal(tab)
                        closed()
                    },
                )
            }
        }
    }
}

/** What the screen says of a terminal that is not open here. */
private fun awayMessage(place: TerminalPlace): String = when (place) {
    is TerminalPlace.Elsewhere -> "This terminal is open on ${place.client}."
    else -> "This terminal is not open on any client."
}

private fun awayAction(place: TerminalPlace): String = if (place is TerminalPlace.Elsewhere) "Take over" else "Open here"

@Composable
private fun ColumnScope.TerminalBody(
    app: LoomApplication,
    tab: TerminalTab,
    away: TerminalPlace?,
    taking: Boolean,
    onTake: () -> Unit,
    onNew: () -> Unit,
    onClose: () -> Unit,
) {
    var sticky by remember { mutableStateOf(StickyModifiers()) }
    var view by remember { mutableStateOf<TerminalView?>(null) }
    val armed by rememberUpdatedState(sticky)

    fun take(): KeyModifiers {
        val modifiers = armed.keys
        sticky = armed.used()
        return modifiers
    }

    val terminal = tab.terminal
    val context = LocalContext.current
    val clipboard = remember(context) { context.getSystemService(ClipboardManager::class.java) }

    fun paste() {
        val text = clipboard?.primaryClip?.takeIf { it.itemCount > 0 }
            ?.getItemAt(0)?.coerceToText(context)?.toString()
        if (!text.isNullOrEmpty()) terminal.paste(text)
    }

    fun copy() {
        val text = terminal.selectedText()
        if (!text.isNullOrEmpty()) clipboard?.setPrimaryClip(ClipData.newPlainText("Terminal", text))
    }

    val dark = isSystemInDarkTheme()
    val colors = MaterialTheme.colorScheme
    val palette = remember(dark, colors) {
        TerminalPalette(
            colors.onSurface.toArgb(),
            colors.surface.toArgb(),
            if (dark) TerminalPalette.DARK else TerminalPalette.LIGHT,
            selection = colors.primary.copy(alpha = 0.35f).toArgb(),
            handle = colors.primary.toArgb(),
        )
    }
    val family = LoomFonts.code
    val resolver = LocalFontFamilyResolver.current
    val typeface = remember(family, resolver) { resolver.resolve(family) }.value as? Typeface ?: Typeface.MONOSPACE
    val textSize = app.settings.terminalTextSize
    val frame = tab.frame

    Box(Modifier.fillMaxWidth().weight(1f)) {
        AndroidView(
            factory = { context ->
                TerminalView(context).apply {
                    listener = object : TerminalView.Listener {
                        override fun onText(text: String) = terminal.sendText(text)

                        override fun onKey(key: TerminalKey, modifiers: KeyModifiers) = terminal.sendKey(key, modifiers)

                        override fun onResize(cols: Int, rows: Int) = terminal.resize(cols.toUShort(), rows.toUShort())

                        override fun onScroll(lines: Int) = terminal.scroll(lines)

                        override fun onTextSize(sp: Float) = app.settings.updateTerminalTextSize(sp)

                        override fun takeModifiers(): KeyModifiers = take()

                        override fun onSelectWord(x: Float, y: Float) = terminal.selectWord(x, y)

                        override fun onExtendSelection(x: Float, y: Float) = terminal.extendSelection(x, y)

                        override fun onMoveSelection(edge: TerminalSelectionEdge, x: Float, y: Float) =
                            terminal.moveSelection(edge, x, y)

                        override fun onSelectAll() = terminal.selectAll()

                        override fun onClearSelection() = terminal.clearSelection()

                        override fun onCopy() = copy()
                    }
                    view = this
                    if (away == null) post { showKeyboard() }
                }
            },
            update = { view ->
                view.palette = palette
                view.setFont(typeface, textSize)
                view.frame = frame
            },
            modifier = Modifier.fillMaxSize(),
        )
        // Another client holds it: the screen stays as it was, under who has it.
        if (away != null) {
            Surface(color = MaterialTheme.colorScheme.surface.copy(alpha = 0.88f), modifier = Modifier.fillMaxSize()) {
                CenteredMessage(awayMessage(away)) {
                    if (taking) {
                        CircularProgressIndicator(Modifier.padding(top = 12.dp))
                    } else {
                        LoomButton(awayAction(away), onTake, modifier = Modifier.padding(top = 12.dp))
                    }
                }
            }
        }
    }
    if (frame != null && (frame.exitStatus != null || frame.ended != null)) {
        TerminalEnded(frame.ended ?: "The shell exited with status ${frame.exitStatus}.", onNew, onClose)
    }
    HorizontalDivider()
    ExtraKeys(
        modifiers = sticky,
        onCtrl = { sticky = sticky.copy(ctrl = sticky.ctrl.tapped()) },
        onAlt = { sticky = sticky.copy(alt = sticky.alt.tapped()) },
        onKey = { key -> terminal.sendKey(key, take()) },
        onText = { text ->
            val modifiers = take()
            if (modifiers.ctrl || modifiers.alt) terminal.sendKey(TerminalKey.Char(text), modifiers) else terminal.sendText(text)
        },
        onInterrupt = { terminal.sendKey(TerminalKey.Char("c"), KeyModifiers(ctrl = true, alt = false, shift = false)) },
        onPaste = ::paste,
        onKeyboard = { view?.showKeyboard() },
    )
}

@Composable
fun TerminalEnded(message: String, onNew: () -> Unit, onClose: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().background(MaterialTheme.colorScheme.secondaryContainer)
            .padding(start = 16.dp, end = 8.dp, top = 6.dp, bottom = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(
            message,
            modifier = Modifier.weight(1f),
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSecondaryContainer,
        )
        LoomButton("New", onNew, style = ButtonStyle.Primary, size = ButtonSize.Small)
        LoomButton("Close", onClose, style = ButtonStyle.Outline, size = ButtonSize.Small)
    }
}

/**
 * The keys a phone's keyboard lacks: Esc, Tab, Ctrl and Alt (tap once for the
 * next key, twice to lock), Ctrl+C, arrows that repeat while held, and a few
 * symbols, with Paste and the keyboard at the end.
 */
@Composable
fun ExtraKeys(
    modifiers: StickyModifiers,
    onCtrl: () -> Unit,
    onAlt: () -> Unit,
    onKey: (TerminalKey) -> Unit,
    onText: (String) -> Unit,
    onInterrupt: () -> Unit,
    onPaste: () -> Unit,
    onKeyboard: () -> Unit,
) {
    Row(
        Modifier
            .fillMaxWidth()
            .background(MaterialTheme.colorScheme.surfaceContainer)
            .padding(vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Row(
            Modifier
                .weight(1f)
                .horizontalScroll(rememberScrollState())
                .padding(horizontal = 4.dp),
            horizontalArrangement = Arrangement.spacedBy(4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            ExtraKey("Esc") { onKey(TerminalKey.Escape) }
            ExtraKey("Tab") { onKey(TerminalKey.Tab) }
            StickyKey("Ctrl", modifiers.ctrl, onCtrl)
            StickyKey("Alt", modifiers.alt, onAlt)
            ExtraKey("^C", description = "Control C", onClick = onInterrupt)
            ExtraKey("←", description = "Left", repeat = true) { onKey(TerminalKey.Left) }
            ExtraKey("↓", description = "Down", repeat = true) { onKey(TerminalKey.Down) }
            ExtraKey("↑", description = "Up", repeat = true) { onKey(TerminalKey.Up) }
            ExtraKey("→", description = "Right", repeat = true) { onKey(TerminalKey.Right) }
            ExtraKey("Home") { onKey(TerminalKey.Home) }
            ExtraKey("End") { onKey(TerminalKey.End) }
            ExtraKey("PgUp", description = "Page up", repeat = true) { onKey(TerminalKey.PageUp) }
            ExtraKey("PgDn", description = "Page down", repeat = true) { onKey(TerminalKey.PageDown) }
            for (symbol in listOf("|", "~", "/", "-", "_", "`")) {
                ExtraKey(symbol) { onText(symbol) }
            }
        }
        IconAction(LoomIcons.ClipboardPaste, "Paste", onPaste, size = 44.dp)
        IconAction(LoomIcons.Keyboard, "Show the keyboard", onKeyboard, size = 44.dp)
    }
}
