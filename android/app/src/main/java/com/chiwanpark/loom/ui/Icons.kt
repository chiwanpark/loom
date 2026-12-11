package com.chiwanpark.loom.ui

import androidx.annotation.DrawableRes
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Icon
import androidx.compose.material3.LocalContentColor
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.composables.icons.lucide.R as Lucide

/** The app's icons: Lucide, the set the desktop client uses. */
object LoomIcons {
    val ALargeSmall = Lucide.drawable.lucide_ic_a_large_small
    val Archive = Lucide.drawable.lucide_ic_archive
    val ArchiveRestore = Lucide.drawable.lucide_ic_archive_restore
    val ArrowDown = Lucide.drawable.lucide_ic_arrow_down
    val ArrowUp = Lucide.drawable.lucide_ic_arrow_up
    val Back = Lucide.drawable.lucide_ic_arrow_left
    val Ban = Lucide.drawable.lucide_ic_ban
    val Bot = Lucide.drawable.lucide_ic_bot
    val Brain = Lucide.drawable.lucide_ic_brain
    val Check = Lucide.drawable.lucide_ic_check
    val CheckCheck = Lucide.drawable.lucide_ic_check_check
    val ChevronLeft = Lucide.drawable.lucide_ic_chevron_left
    val ChevronRight = Lucide.drawable.lucide_ic_chevron_right
    val ChevronsUp = Lucide.drawable.lucide_ic_chevrons_up
    val ChevronsUpDown = Lucide.drawable.lucide_ic_chevrons_up_down
    val Circle = Lucide.drawable.lucide_ic_circle
    val CircleCheck = Lucide.drawable.lucide_ic_circle_check
    val CircleDot = Lucide.drawable.lucide_ic_circle_dot
    val CircleX = Lucide.drawable.lucide_ic_circle_x
    val ClipboardPaste = Lucide.drawable.lucide_ic_clipboard_paste
    val Cloud = Lucide.drawable.lucide_ic_cloud
    val Container = Lucide.drawable.lucide_ic_container
    val Copy = Lucide.drawable.lucide_ic_copy
    val CornerDownRight = Lucide.drawable.lucide_ic_corner_down_right
    val Download = Lucide.drawable.lucide_ic_download
    val Eraser = Lucide.drawable.lucide_ic_eraser
    val ExternalLink = Lucide.drawable.lucide_ic_external_link
    val Eye = Lucide.drawable.lucide_ic_eye
    val EyeOff = Lucide.drawable.lucide_ic_eye_off
    val File = Lucide.drawable.lucide_ic_file
    val FileCode = Lucide.drawable.lucide_ic_file_code
    val FileMinus = Lucide.drawable.lucide_ic_file_minus
    val FilePen = Lucide.drawable.lucide_ic_file_pen
    val FilePlus = Lucide.drawable.lucide_ic_file_plus
    val FileSymlink = Lucide.drawable.lucide_ic_file_symlink
    val Folder = Lucide.drawable.lucide_ic_folder
    val FolderGit = Lucide.drawable.lucide_ic_folder_git_2
    val FolderPlus = Lucide.drawable.lucide_ic_folder_plus
    val FolderSymlink = Lucide.drawable.lucide_ic_folder_symlink
    val FolderUp = Lucide.drawable.lucide_ic_folder_up
    val FoldVertical = Lucide.drawable.lucide_ic_fold_vertical
    val Gauge = Lucide.drawable.lucide_ic_gauge
    val GitCompare = Lucide.drawable.lucide_ic_git_compare
    val Image = Lucide.drawable.lucide_ic_image
    val ImagePlus = Lucide.drawable.lucide_ic_image_plus
    val Info = Lucide.drawable.lucide_ic_info
    val Jobs = Lucide.drawable.lucide_ic_square_terminal
    val Keyboard = Lucide.drawable.lucide_ic_keyboard
    val KeyRound = Lucide.drawable.lucide_ic_key_round
    val Layers = Lucide.drawable.lucide_ic_layers
    val ListEnd = Lucide.drawable.lucide_ic_list_end
    val Loader = Lucide.drawable.lucide_ic_loader
    val LoaderCircle = Lucide.drawable.lucide_ic_loader_circle
    val Lock = Lucide.drawable.lucide_ic_lock
    val MessageSquareCode = Lucide.drawable.lucide_ic_message_square_code
    val MessageSquareOff = Lucide.drawable.lucide_ic_message_square_off
    val MessageSquarePlus = Lucide.drawable.lucide_ic_message_square_plus
    val Minus = Lucide.drawable.lucide_ic_minus
    val More = Lucide.drawable.lucide_ic_ellipsis_vertical
    val Notes = Lucide.drawable.lucide_ic_notebook_pen
    val Palette = Lucide.drawable.lucide_ic_palette
    val Pencil = Lucide.drawable.lucide_ic_pencil
    val Plug = Lucide.drawable.lucide_ic_plug
    val Plus = Lucide.drawable.lucide_ic_plus
    val QrCode = Lucide.drawable.lucide_ic_qr_code
    val Refresh = Lucide.drawable.lucide_ic_refresh_cw
    val Save = Lucide.drawable.lucide_ic_save
    val ScrollText = Lucide.drawable.lucide_ic_scroll_text
    val Search = Lucide.drawable.lucide_ic_search
    val Send = Lucide.drawable.lucide_ic_send_horizontal
    val Server = Lucide.drawable.lucide_ic_server
    val ShieldAlert = Lucide.drawable.lucide_ic_shield_alert
    val ShieldCheck = Lucide.drawable.lucide_ic_shield_check
    val ShieldQuestion = Lucide.drawable.lucide_ic_shield_question_mark
    val ShieldX = Lucide.drawable.lucide_ic_shield_x
    val Stop = Lucide.drawable.lucide_ic_square
    val Tasks = Lucide.drawable.lucide_ic_list_todo
    val Terminal = Lucide.drawable.lucide_ic_square_terminal
    val Trash = Lucide.drawable.lucide_ic_trash_2
    val TriangleAlert = Lucide.drawable.lucide_ic_triangle_alert
    val Undo = Lucide.drawable.lucide_ic_undo_2
    val WrapText = Lucide.drawable.lucide_ic_text_wrap
    val X = Lucide.drawable.lucide_ic_x
}

/** A Lucide icon, 24 dp by default, in the current content color. */
@Composable
fun LoomIcon(
    @DrawableRes icon: Int,
    contentDescription: String?,
    modifier: Modifier = Modifier,
    size: Dp = 24.dp,
    tint: Color = LocalContentColor.current,
) {
    Icon(painterResource(icon), contentDescription, modifier.size(size), tint)
}

/** A loader icon that turns, for work in progress. */
@Composable
fun SpinningIcon(
    contentDescription: String?,
    modifier: Modifier = Modifier,
    size: Dp = 16.dp,
    tint: Color = LocalContentColor.current,
) {
    val turn by rememberInfiniteTransition(label = "spin").animateFloat(
        initialValue = 0f,
        targetValue = 360f,
        animationSpec = infiniteRepeatable(tween(1000, easing = LinearEasing), RepeatMode.Restart),
        label = "angle",
    )
    LoomIcon(LoomIcons.LoaderCircle, contentDescription, modifier.rotate(turn), size, tint)
}
