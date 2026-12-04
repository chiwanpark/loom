package com.chiwanpark.loom.ui

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.ImageDecoder
import android.net.Uri
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.foundation.Image
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.LocalMinimumInteractiveComponentSize
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.chiwanpark.loom.DraftImage
import com.chiwanpark.loom.core.Delivery
import com.chiwanpark.loom.core.ImageData
import com.chiwanpark.loom.core.Policy
import com.chiwanpark.loom.core.Reasoning
import com.chiwanpark.loom.core.SlashSuggestion
import com.chiwanpark.loom.core.WaitingMessage
import com.chiwanpark.loom.ui.components.ButtonStyle
import com.chiwanpark.loom.ui.components.IconAction
import java.io.ByteArrayOutputStream
import java.io.IOException
import java.nio.ByteBuffer
import java.util.Locale
import kotlin.math.max
import kotlin.math.roundToInt
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

const val MAX_DRAFT_IMAGES = 5
const val MAX_PROMPT_IMAGE_BYTES = 12 * 1024 * 1024
private const val MAX_IMAGE_SIDE = 2048
private const val MAX_IMAGE_BYTES = 5 * 1024 * 1024
private const val THUMBNAIL_SIDE = 192
private val KEPT_TYPES = setOf("image/png", "image/jpeg", "image/webp", "image/gif")

suspend fun loadDraftImage(context: Context, uri: Uri): DraftImage = withContext(Dispatchers.IO) {
    val resolver = context.contentResolver
    val type = resolver.getType(uri)
    val bytes = resolver.openInputStream(uri)?.use { it.readBytes() } ?: throw IOException("Could not read the image")
    var side = 0
    val bitmap = try {
        ImageDecoder.decodeBitmap(ImageDecoder.createSource(ByteBuffer.wrap(bytes))) { decoder, info, _ ->
            side = max(info.size.width, info.size.height)
            if (side > MAX_IMAGE_SIDE) {
                val scale = MAX_IMAGE_SIDE.toFloat() / side
                decoder.setTargetSize(
                    (info.size.width * scale).roundToInt().coerceAtLeast(1),
                    (info.size.height * scale).roundToInt().coerceAtLeast(1),
                )
            }
            decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
        }
    } catch (e: ImageDecoder.DecodeException) {
        throw IOException("Loom cannot read this image", e)
    }
    val image = if (type in KEPT_TYPES && bytes.size <= MAX_IMAGE_BYTES && side <= MAX_IMAGE_SIDE) {
        ImageData(type!!, bytes)
    } else {
        ImageData("image/jpeg", jpeg(bitmap))
    }
    if (image.data.size > MAX_IMAGE_BYTES) throw IOException("The image is larger than 5 MiB")
    DraftImage(image, thumbnail(bitmap))
}

private fun jpeg(bitmap: Bitmap): ByteArray {
    val opaque = if (bitmap.hasAlpha()) {
        Bitmap.createBitmap(bitmap.width, bitmap.height, Bitmap.Config.ARGB_8888).also {
            Canvas(it).apply {
                drawColor(android.graphics.Color.WHITE)
                drawBitmap(bitmap, 0f, 0f, null)
            }
        }
    } else {
        bitmap
    }
    return ByteArrayOutputStream().use { out ->
        opaque.compress(Bitmap.CompressFormat.JPEG, 88, out)
        out.toByteArray()
    }
}

private fun thumbnail(bitmap: Bitmap): Bitmap {
    val side = max(bitmap.width, bitmap.height)
    if (side <= THUMBNAIL_SIDE) return bitmap
    val scale = THUMBNAIL_SIDE.toFloat() / side
    return Bitmap.createScaledBitmap(
        bitmap,
        (bitmap.width * scale).roundToInt().coerceAtLeast(1),
        (bitmap.height * scale).roundToInt().coerceAtLeast(1),
        true,
    )
}

@Composable
fun Composer(
    text: String,
    onTextChange: (String) -> Unit,
    images: List<DraftImage>,
    onAttach: () -> Unit,
    onRemoveImage: (DraftImage) -> Unit,
    busy: Boolean,
    enabled: Boolean,
    suggestions: List<SlashSuggestion>,
    onRunSuggestion: (SlashSuggestion) -> Unit,
    onCompleteSuggestion: (SlashSuggestion) -> Unit,
    onSend: (Delivery) -> Unit,
    onStop: () -> Unit,
    controls: @Composable RowScope.() -> Unit,
) {
    val canSend = enabled && (text.isNotBlank() || images.isNotEmpty())
    fun send(chosen: Delivery) {
        if (canSend) onSend(chosen)
    }
    Column(
        Modifier
            .fillMaxWidth()
            .padding(start = LoomSpacing.chatEdge, end = LoomSpacing.chatEdge, top = 4.dp, bottom = 8.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        if (enabled && suggestions.isNotEmpty()) {
            SlashMenu(suggestions, onRun = onRunSuggestion, onComplete = onCompleteSuggestion)
        }
        Surface(
            modifier = Modifier.fillMaxWidth(),
            shape = LoomShapes.large,
            color = MaterialTheme.colorScheme.surfaceContainerHigh,
        ) {
            Column {
                if (images.isNotEmpty()) DraftImages(images, onRemoveImage)
                PromptField(
                    text = text,
                    onTextChange = onTextChange,
                    placeholder = if (busy) "Tap to queue, hold to steer" else "Message, or / for commands",
                    onCtrlEnter = { send(if (busy) Delivery.STEER else Delivery.QUEUE) },
                )
                Row(
                    Modifier.fillMaxWidth().padding(start = 6.dp, end = 6.dp, bottom = 6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    CompositionLocalProvider(LocalMinimumInteractiveComponentSize provides Dp.Unspecified) {
                        IconAction(
                            LoomIcons.Plus,
                            "Attach images",
                            onAttach,
                            enabled = enabled && images.size < MAX_DRAFT_IMAGES,
                        )
                        controls()
                        AnimatedVisibility(busy, enter = fadeIn() + scaleIn(), exit = fadeOut() + scaleOut()) {
                            IconAction(
                                LoomIcons.Stop,
                                "Stop",
                                onStop,
                                style = ButtonStyle.Danger,
                                enabled = enabled,
                                iconSize = 16.dp,
                                haptic = HapticFeedbackType.Reject,
                                modifier = Modifier.padding(end = 4.dp),
                            )
                        }
                        IconAction(
                            LoomIcons.ArrowUp,
                            if (busy) "Queue" else "Send",
                            { send(Delivery.QUEUE) },
                            style = ButtonStyle.Accent,
                            enabled = canSend,
                            haptic = HapticFeedbackType.Confirm,
                            onLongClick = if (busy) ({ send(Delivery.STEER) }) else null,
                            longClickLabel = if (busy) "Steer" else null,
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun PromptField(text: String, onTextChange: (String) -> Unit, placeholder: String, onCtrlEnter: () -> Unit) {
    val style = MaterialTheme.typography.bodyLarge.copy(color = MaterialTheme.colorScheme.onSurface)
    var field by remember { mutableStateOf(TextFieldValue(text, TextRange(text.length))) }
    if (field.text != text) field = TextFieldValue(text, TextRange(text.length))
    BasicTextField(
        value = field,
        onValueChange = {
            field = it
            onTextChange(it.text)
        },
        textStyle = style,
        cursorBrush = SolidColor(MaterialTheme.colorScheme.primary),
        maxLines = 6,
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 40.dp)
            .onPreviewKeyEvent { event ->
                if (event.type == KeyEventType.KeyDown && event.key == Key.Enter && event.isCtrlPressed) {
                    onCtrlEnter()
                    true
                } else {
                    false
                }
            },
        decorationBox = { inner ->
            Box(
                Modifier.padding(start = 16.dp, end = 16.dp, top = 12.dp, bottom = 4.dp),
                contentAlignment = Alignment.CenterStart,
            ) {
                if (text.isEmpty()) {
                    Text(
                        placeholder,
                        style = style,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                inner()
            }
        },
    )
}

@Composable
private fun DraftImages(images: List<DraftImage>, onRemove: (DraftImage) -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .horizontalScroll(rememberScrollState())
            .padding(start = 8.dp, end = 8.dp, top = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        for ((index, image) in images.withIndex()) {
            Box {
                val bitmap = remember(image) { image.thumbnail.asImageBitmap() }
                Image(
                    bitmap,
                    "Image ${index + 1}",
                    contentScale = ContentScale.Crop,
                    modifier = Modifier.size(64.dp).clip(LoomShapes.medium),
                )
                IconAction(
                    LoomIcons.X,
                    "Remove image ${index + 1}",
                    { onRemove(image) },
                    style = ButtonStyle.Tonal,
                    size = 24.dp,
                    iconSize = 14.dp,
                    modifier = Modifier.align(Alignment.TopEnd).padding(2.dp),
                )
            }
        }
    }
}

@Composable
fun SlashMenu(
    suggestions: List<SlashSuggestion>,
    onRun: (SlashSuggestion) -> Unit,
    onComplete: (SlashSuggestion) -> Unit,
) {
    val scheme = MaterialTheme.colorScheme
    Surface(
        shape = LoomShapes.large,
        color = scheme.surfaceContainerHigh,
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(Modifier.heightIn(max = 264.dp).verticalScroll(rememberScrollState()).padding(vertical = 6.dp)) {
            for (suggestion in suggestions) {
                val unavailable = suggestion.unavailable
                Row(
                    Modifier
                        .fillMaxWidth()
                        .clickable(onClickLabel = "Run", role = Role.Button) { onRun(suggestion) }
                        .semantics {
                            if (unavailable != null) stateDescription = unavailable
                        }
                        .heightIn(min = 48.dp)
                        .padding(start = 16.dp, end = 4.dp, top = 6.dp, bottom = 6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Column(Modifier.weight(1f)) {
                        Text(
                            suggestion.usage,
                            style = MaterialTheme.typography.bodyMedium,
                            fontFamily = LoomFonts.code,
                            color = if (unavailable != null) scheme.onSurfaceVariant else scheme.onSurface,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        Text(
                            unavailable ?: suggestion.description,
                            style = MaterialTheme.typography.bodySmall,
                            color = scheme.onSurfaceVariant,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                    if (suggestion.takesArgument && unavailable == null) {
                        IconAction(
                            LoomIcons.Pencil,
                            "Add an argument to ${suggestion.usage.substringBefore(' ')}",
                            { onComplete(suggestion) },
                            size = 40.dp,
                            iconSize = 18.dp,
                        )
                    }
                }
            }
        }
    }
}

@Composable
fun RowScope.SessionControls(
    model: String?,
    reasoning: Reasoning?,
    policy: Policy?,
    commentGuard: Boolean?,
    contextTokens: ULong?,
    contextWindow: ULong?,
    enabled: Boolean,
    onModel: () -> Unit,
    onPolicy: () -> Unit,
    onCommentGuard: () -> Unit,
) {
    Box(Modifier.weight(1f)) {
        ModelButton(model, reasoning, contextTokens, contextWindow, enabled, onModel)
    }
    policy?.let {
        IconAction(
            policyIcon(it),
            "Tool calls: ${policyLabel(it)}",
            onPolicy,
            enabled = enabled,
            iconSize = 18.dp,
            tint = if (it == Policy.ALLOW_HARMFUL) LoomColors.attention else null,
        )
    }
    commentGuard?.let {
        IconAction(
            if (it) LoomIcons.MessageSquareCode else LoomIcons.MessageSquareOff,
            "Comment guard: ${commentGuardLabel(it)}",
            onCommentGuard,
            enabled = enabled,
            iconSize = 18.dp,
        )
    }
}

@Composable
private fun ModelButton(
    model: String?,
    reasoning: Reasoning?,
    contextTokens: ULong?,
    contextWindow: ULong?,
    enabled: Boolean,
    onClick: () -> Unit,
) {
    val name = model?.substringAfter('/') ?: "No model"
    val effort = reasoning?.let(::reasoningLabel)
    val context = contextTokens?.let { contextUsage(it, contextWindow) }
    val scheme = MaterialTheme.colorScheme
    Row(
        Modifier
            .heightIn(min = 40.dp)
            .clip(LoomShapes.pill)
            .clickable(enabled = enabled, onClickLabel = "Change", role = Role.Button, onClick = onClick)
            .semantics(mergeDescendants = true) {
                contentDescription = listOfNotNull(
                    "Model: $name",
                    effort?.let { "reasoning effort: $it" },
                    contextTokens?.let { tokens ->
                        "context used: ${formatTokens(tokens)}" +
                            (contextWindow?.let { " of ${formatTokens(it)}" } ?: "")
                    },
                ).joinToString(", ")
            }
            .padding(horizontal = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        LoomIcon(LoomIcons.Bot, null, size = 18.dp, tint = scheme.onSurfaceVariant)
        Column(Modifier.weight(1f, fill = false)) {
            Text(
                name,
                style = MaterialTheme.typography.labelLarge,
                color = scheme.onSurface,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            val detail = listOfNotNull(effort, context)
            if (detail.isNotEmpty()) {
                Text(
                    detail.joinToString(" · "),
                    style = MaterialTheme.typography.labelSmall,
                    color = scheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

private fun policyIcon(policy: Policy): Int = when (policy) {
    Policy.ASK -> LoomIcons.ShieldQuestion
    Policy.ALLOW -> LoomIcons.ShieldCheck
    Policy.ALLOW_HARMFUL -> LoomIcons.ShieldAlert
    Policy.DENY -> LoomIcons.ShieldX
}

@Composable
fun WaitingMessages(messages: List<WaitingMessage>, enabled: Boolean, onTakeBack: (ULong) -> Unit) {
    if (messages.isEmpty()) return
    Column(
        Modifier.fillMaxWidth().padding(horizontal = LoomSpacing.chatEdge, vertical = 4.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        for (message in messages) {
            val steer = message.delivery == Delivery.STEER
            Surface(
                shape = LoomShapes.medium,
                color = if (steer) LoomColors.accentContainer else MaterialTheme.colorScheme.surfaceContainer,
                contentColor = if (steer) LoomColors.onAccentContainer else MaterialTheme.colorScheme.onSurface,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Row(
                    Modifier.padding(start = LoomSpacing.inset, end = 2.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    LoomIcon(if (steer) LoomIcons.CornerDownRight else LoomIcons.ListEnd, null, size = 14.dp)
                    Text(if (steer) "Steer" else "Queued", style = MaterialTheme.typography.labelMedium)
                    Text(
                        message.text.replace('\n', ' '),
                        style = MaterialTheme.typography.bodySmall,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f),
                    )
                    IconAction(
                        LoomIcons.X,
                        "Take back to edit",
                        { onTakeBack(message.id) },
                        enabled = enabled,
                        size = 32.dp,
                        iconSize = 16.dp,
                    )
                }
            }
        }
    }
}

fun formatTokens(tokens: ULong): String = when {
    tokens >= 1_000_000u -> String.format(Locale.ROOT, "%.1f", tokens.toDouble() / 1_000_000).removeSuffix(".0") + "M"
    tokens >= 1_000u -> "${tokens / 1_000u}K"
    else -> tokens.toString()
}

fun contextUsage(tokens: ULong, window: ULong?): String =
    when (window) {
        null -> "${formatTokens(tokens)} context"
        else -> "${formatTokens(tokens)} / ${formatTokens(window)}"
    }
