package dev.convex.embedded.notes

import android.content.Context
import android.text.format.DateUtils
import androidx.annotation.DrawableRes
import androidx.compose.animation.Crossfade
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.google.mlkit.vision.barcode.common.Barcode
import com.google.mlkit.vision.codescanner.GmsBarcodeScannerOptions
import com.google.mlkit.vision.codescanner.GmsBarcodeScanning
import com.google.zxing.EncodeHintType
import com.google.zxing.qrcode.decoder.ErrorCorrectionLevel
import com.google.zxing.qrcode.encoder.Encoder
import dev.convex.android.ClientException
import dev.convex.android.SessionState
import androidx.compose.material3.Icon as MaterialIcon

/** The drawable of each meaning of the one icon map (`demos/notes/lib/icons.ts`): Material Symbols Rounded. */
@get:DrawableRes
val Icon.drawable: Int
    get() = when (this) {
        Icon.page -> R.drawable.ic_description
        Icon.space -> R.drawable.ic_stacks
        Icon.locked -> R.drawable.ic_lock
        Icon.shared -> R.drawable.ic_group
        Icon.new -> R.drawable.ic_add
        Icon.compose -> R.drawable.ic_edit_note
        Icon.search -> R.drawable.ic_search
        Icon.history -> R.drawable.ic_history
        Icon.trash -> R.drawable.ic_delete
        Icon.restore -> R.drawable.ic_restore
        Icon.favorite -> R.drawable.ic_star
        Icon.favorited -> R.drawable.ic_star_fill1
        Icon.invite -> R.drawable.ic_person_add
        Icon.devices -> R.drawable.ic_devices
        Icon.nearby -> R.drawable.ic_wifi_tethering
        Icon.sealed -> R.drawable.ic_shield_lock
        Icon.verified -> R.drawable.ic_verified
        Icon.showCode -> R.drawable.ic_qr_code_2
        Icon.scanCode -> R.drawable.ic_qr_code_scanner
        Icon.synced -> R.drawable.ic_cloud_done
        Icon.syncing -> R.drawable.ic_sync
        Icon.offline -> R.drawable.ic_cloud_off
        Icon.refused -> R.drawable.ic_warning
        Icon.comment -> R.drawable.ic_chat_bubble
        Icon.drag -> R.drawable.ic_drag_indicator
        Icon.more -> R.drawable.ic_more_horiz
        Icon.disclosure -> R.drawable.ic_chevron_right
        Icon.image -> R.drawable.ic_image
        Icon.file -> R.drawable.ic_attach_file
        Icon.text -> R.drawable.ic_title
        Icon.bulleted -> R.drawable.ic_format_list_bulleted
        Icon.numbered -> R.drawable.ic_format_list_numbered
        Icon.todo -> R.drawable.ic_check_box
        Icon.toggle -> R.drawable.ic_arrow_right
        Icon.quote -> R.drawable.ic_format_quote
        Icon.callout -> R.drawable.ic_lightbulb
        Icon.code -> R.drawable.ic_code
        Icon.divider -> R.drawable.ic_horizontal_rule
        Icon.table -> R.drawable.ic_table
        Icon.settings -> R.drawable.ic_settings
        Icon.account -> R.drawable.ic_account_circle
        Icon.bold -> R.drawable.ic_format_bold
        Icon.italic -> R.drawable.ic_format_italic
        Icon.underline -> R.drawable.ic_format_underlined
        Icon.strike -> R.drawable.ic_strikethrough_s
        Icon.link -> R.drawable.ic_link
        Icon.copy -> R.drawable.ic_content_copy
        Icon.turn -> R.drawable.ic_swap_horiz
        Icon.open -> R.drawable.ic_open_in_new
        Icon.close -> R.drawable.ic_close
        Icon.back -> R.drawable.ic_arrow_back
        Icon.expand -> R.drawable.ic_expand_more
        Icon.check -> R.drawable.ic_check
        Icon.home -> R.drawable.ic_home
        Icon.sidebar -> R.drawable.ic_left_panel_close
        Icon.signOut -> R.drawable.ic_logout
        Icon.reaction -> R.drawable.ic_add_reaction
        Icon.keyboard -> R.drawable.ic_keyboard
        Icon.heading1 -> R.drawable.ic_format_h1
        Icon.heading2 -> R.drawable.ic_format_h2
        Icon.heading3 -> R.drawable.ic_format_h3
    }

/** One meaning of the icon map, at one of the theme's icon sizes. */
@Composable
fun Glyph(icon: Icon, modifier: Modifier = Modifier, size: Dp = Theme.iconLg, tint: Color = LocalContentColor.current, description: String? = null) {
    MaterialIcon(painterResource(icon.drawable), contentDescription = description, tint = tint, modifier = modifier.size(size))
}

/** A drawable glyph the map has no meaning for (close, back, menu). */
@Composable
fun Glyph(@DrawableRes drawable: Int, modifier: Modifier = Modifier, size: Dp = Theme.iconLg, tint: Color = LocalContentColor.current, description: String? = null) {
    MaterialIcon(painterResource(drawable), contentDescription = description, tint = tint, modifier = modifier.size(size))
}

/** Where the device's writes and links stand, the pill's one look on every platform (§8.7). */
enum class Phase(val label: String, val icon: Icon) {
    Connecting("Connecting", Icon.syncing),
    Synced("Synced", Icon.synced),
    Syncing("Syncing", Icon.syncing),
    Offline("Offline", Icon.offline),
    Outdated("Update to keep syncing", Icon.refused),
    Stopped("Sync stopped", Icon.refused),
}

fun phase(connection: Connection): Phase =
    when {
        connection.outdated -> Phase.Outdated
        connection.failure != null -> Phase.Stopped
        connection.link == Connection.Link.Online && connection.pending -> Phase.Syncing
        connection.link == Connection.Link.Online -> Phase.Synced
        connection.link == Connection.Link.Offline -> Phase.Offline
        else -> Phase.Connecting
    }

@Composable
fun Phase.tone(): Color =
    when (this) {
        Phase.Connecting, Phase.Syncing -> palette.statusSyncing
        Phase.Synced -> palette.statusSynced
        Phase.Offline -> palette.statusOffline
        Phase.Outdated, Phase.Stopped -> palette.statusRejected
    }

/** The links the peer session holds, 0 while closed. */
fun links(session: SessionState): Int = (session as? SessionState.Open)?.links ?: 0

/**
 * Where the writes stand in one short line: the phase, the devices linked, and offline or stopped
 * what waits to send. The code sync stopped by is never in it: [Stopped] says it on a tap.
 */
fun spoken(connection: Connection, session: SessionState): String {
    val shown = phase(connection)
    val linked = links(session)
    return buildList {
        add(shown.label)
        if (linked > 0) add("Linked to $linked device${if (linked == 1) "" else "s"}")
        if (shown == Phase.Offline || shown == Phase.Stopped) add(if (connection.unsent > 0) "${connection.unsent} to send" else "Saved on this device")
    }.joinToString(" · ")
}

/**
 * Why sync stopped, as Material's alert dialog says it: the failure's message, its code selectable
 * in monospace, and what the device keeps meanwhile.
 */
@Composable
fun Stopped(failure: ClientException.EmbeddedException, unsent: Int, close: () -> Unit) {
    AlertDialog(
        onDismissRequest = close,
        icon = { Glyph(Icon.refused, tint = palette.statusRejected) },
        title = { Text(Phase.Stopped.label, style = Type.title) },
        text = {
            Column {
                Text(failure.msg, style = Type.body, color = palette.contentPrimary)
                Spacer(Modifier.height(Theme.spaceMd))
                SelectionContainer {
                    Text(failure.code.code, style = Type.mono, color = palette.statusRejected)
                }
                Spacer(Modifier.height(Theme.spaceMd))
                Text(
                    (if (unsent > 0) "$unsent edit${if (unsent == 1) " is" else "s are"} saved on this device. " else "") +
                        "Edits continue here; sync resumes when the network returns or the app reopens.",
                    style = Type.footnote,
                    color = palette.contentSecondary,
                )
            }
        },
        confirmButton = { TextButton(onClick = close) { Text("OK") } },
    )
}

/**
 * The status as one glyph in its phase's tone beside the account, and a `status.peer` dot while
 * the session links any device (§8.7: Offline, Syncing, Linked). Its words are the account menu's.
 */
@Composable
fun StatusGlyph(connection: Connection, session: SessionState, modifier: Modifier = Modifier) {
    val linked = links(session)
    Row(modifier.semantics(mergeDescendants = true) { contentDescription = spoken(connection, session) }, verticalAlignment = Alignment.CenterVertically) {
        Crossfade(phase(connection), animationSpec = tween(Theme.motionQuick), label = "status") { phase ->
            Glyph(phase.icon, size = Theme.iconSm, tint = phase.tone())
        }
        if (linked > 0) {
            Spacer(Modifier.width(4.dp))
            Box(Modifier.size(6.dp).background(palette.statusPeer, CircleShape))
        }
    }
}

/** The status glyph as a badge on the avatar, ringed in the search bar's fill. */
@Composable
fun StatusBadge(connection: Connection, modifier: Modifier = Modifier) {
    Box(modifier.size(18.dp).background(palette.backgroundInset, CircleShape), contentAlignment = Alignment.Center) {
        Crossfade(phase(connection), animationSpec = tween(Theme.motionQuick), label = "badge") { phase ->
            Glyph(phase.icon, size = 12.dp, tint = phase.tone())
        }
    }
}

/** A region with nothing to show (§8.7 Empty): its icon at 32, a headline, a line, at most one primary button. */
@Composable
fun Empty(icon: Icon, title: String, line: String, modifier: Modifier = Modifier, action: Pair<String, () -> Unit>? = null) {
    Box(modifier.fillMaxSize().padding(Theme.spaceXxl), contentAlignment = Alignment.Center) {
        Column(Modifier.widthIn(max = 340.dp), horizontalAlignment = Alignment.CenterHorizontally) {
            Glyph(icon, size = 32.dp, tint = palette.contentTertiary)
            Spacer(Modifier.height(Theme.spaceMd))
            Text(title, style = Type.headline, color = palette.contentPrimary, textAlign = TextAlign.Center)
            Spacer(Modifier.height(Theme.spaceXs))
            Text(line, style = Type.body, color = palette.contentSecondary, textAlign = TextAlign.Center)
            action?.let { (label, run) ->
                Spacer(Modifier.height(Theme.spaceLg))
                Primary(label, run)
            }
        }
    }
}

/** A region waiting on its query (§8.7 Loading): one small native indicator, never a skeleton. */
@Composable
fun Waiting(modifier: Modifier = Modifier) {
    Box(modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
        CircularProgressIndicator(Modifier.size(24.dp), strokeWidth = 2.5.dp, color = palette.contentTertiary)
    }
}

/** The screen's one primary action, in the accent. */
@Composable
fun Primary(label: String, run: () -> Unit, modifier: Modifier = Modifier, icon: Icon? = null, enabled: Boolean = true) {
    Button(
        onClick = run,
        enabled = enabled,
        shape = RoundedCornerShape(Theme.radiusSmall),
        colors = ButtonDefaults.buttonColors(containerColor = palette.accentBase, contentColor = palette.contentOnAccent),
        modifier = modifier,
    ) {
        icon?.let {
            Glyph(it, size = Theme.iconMd)
            Spacer(Modifier.width(Theme.spaceSm))
        }
        Text(label, style = Type.label)
    }
}

/** An inline banner on `background.error` with the typed message (§8.7 Error). */
@Composable
fun ErrorBanner(message: String, modifier: Modifier = Modifier) {
    Surface(color = palette.backgroundError, shape = RoundedCornerShape(Theme.radiusSmall), modifier = modifier.fillMaxWidth()) {
        Row(Modifier.padding(horizontal = Theme.spaceMd, vertical = 10.dp), verticalAlignment = Alignment.CenterVertically) {
            Glyph(Icon.refused, size = Theme.iconMd, tint = palette.contentError)
            Spacer(Modifier.width(Theme.spaceSm))
            Text(message, style = Type.footnote, color = palette.contentError)
        }
    }
}

/**
 * Sealed content this device cannot read (§8.7): an inset row with the lock glyph and why, never
 * a stand-in text; forged content the same in `status.rejected`.
 */
@Composable
fun SealedRow(locked: Boolean, forged: Boolean = false, modifier: Modifier = Modifier) {
    val tone = if (forged) palette.statusRejected else palette.contentSecondary
    Surface(color = palette.backgroundInset, shape = RoundedCornerShape(Theme.radiusSmall), modifier = modifier.fillMaxWidth()) {
        Row(Modifier.padding(horizontal = Theme.spaceMd, vertical = 10.dp), verticalAlignment = Alignment.CenterVertically) {
            Glyph(if (forged) Icon.refused else Icon.locked, size = Theme.iconMd, tint = if (forged) tone else palette.statusSealed)
            Spacer(Modifier.width(Theme.spaceSm))
            Text(
                when {
                    forged -> "This content could not be verified"
                    locked -> "Encrypted. Unlock this device to read it"
                    else -> "Waiting for the key"
                },
                style = Type.footnote,
                color = tone,
            )
        }
    }
}

/** A sidebar section's header: `caption` medium in `content.tertiary`, sentence case. */
@Composable
fun Section(label: String, modifier: Modifier = Modifier, trailing: @Composable (() -> Unit)? = null) {
    Row(modifier.fillMaxWidth().padding(start = 12.dp, end = 4.dp, top = Theme.spaceLg, bottom = Theme.spaceXs), verticalAlignment = Alignment.CenterVertically) {
        Text(label, style = Type.caption, color = palette.contentTertiary, modifier = Modifier.weight(1f))
        trailing?.invoke()
    }
}

/** A person's avatar: their initial on their presence color. */
@Composable
fun Avatar(name: String, size: Dp, modifier: Modifier = Modifier) {
    val colors = with(palette) { listOf(presenceBrown, presenceRed, presenceOrange, presenceYellow, presenceGreen, presenceBlue, presencePurple, presencePink) }
    val tone = colors[Math.floorMod(name.lowercase().hashCode(), colors.size)]
    Box(modifier.size(size).background(tone, CircleShape), contentAlignment = Alignment.Center) {
        Text(name.trim().take(1).uppercase(), style = Type.caption.copy(fontSize = Type.caption.fontSize * (size.value / 24f)), color = Color.White)
    }
}

/**
 * A code drawn as a soft QR: round dots in ink, finder patterns as rounded squares in the accent,
 * on `background.secondary` with a quiet zone (the tap-approval design’s §2.2). The text is carried
 * as it is, which `keys.unlock` reads back (docs/spec/sync/keys.yaml, Texts).
 */
@Composable
fun Qr(text: String, modifier: Modifier = Modifier, size: Dp = 224.dp) {
    val matrix = remember(text) {
        runCatching { Encoder.encode(text, ErrorCorrectionLevel.M, mapOf(EncodeHintType.CHARACTER_SET to "UTF-8")).matrix }.getOrNull()
    }
    val ink = palette.contentPrimary
    val accent = palette.accentBase
    Surface(color = palette.backgroundSecondary, shape = RoundedCornerShape(Theme.radiusMedium), modifier = modifier.size(size)) {
        if (matrix == null) return@Surface
        Canvas(Modifier.padding(14.dp).aspectRatio(1f).semantics { contentDescription = "Code" }) {
            val count = matrix.width
            val cell = this.size.width / count
            fun finder(x: Int, y: Int) = (x < 7 && y < 7) || (x >= count - 7 && y < 7) || (x < 7 && y >= count - 7)
            for (y in 0 until count) for (x in 0 until count) {
                if (matrix.get(x, y).toInt() != 1 || finder(x, y)) continue
                drawCircle(ink, radius = cell * 0.42f, center = Offset((x + 0.5f) * cell, (y + 0.5f) * cell))
            }
            for ((fx, fy) in listOf(0 to 0, count - 7 to 0, 0 to count - 7)) {
                val stroke = cell
                drawRoundRect(
                    accent,
                    topLeft = Offset(fx * cell + stroke / 2, fy * cell + stroke / 2),
                    size = Size(7 * cell - stroke, 7 * cell - stroke),
                    cornerRadius = CornerRadius(cell * 2f),
                    style = Stroke(stroke),
                )
                drawRoundRect(
                    accent,
                    topLeft = Offset((fx + 2) * cell, (fy + 2) * cell),
                    size = Size(3 * cell, 3 * cell),
                    cornerRadius = CornerRadius(cell),
                )
            }
        }
    }
}

/** [text] cut into groups of [size], joined by [separator]: a code in four groups, a fingerprint in fives. */
fun grouped(text: String, size: Int, separator: String): String = text.filter { !it.isWhitespace() && it != '-' }.chunked(size).joinToString(separator)

/**
 * Reads a code with the Google code scanner: no camera permission, the scan runs in Play
 * services' own screen. One scanner for every code (the tap-approval design’s §2.1): the text goes
 * to `keys.unlock`, which decides what it is.
 */
fun scan(context: Context, read: (String) -> Unit, failed: (String) -> Unit) {
    val options = GmsBarcodeScannerOptions.Builder().setBarcodeFormats(Barcode.FORMAT_QR_CODE).enableAutoZoom().build()
    val scanner = GmsBarcodeScanning.getClient(context, options)
    scanner.startScan()
        .addOnSuccessListener { barcode -> barcode.rawValue?.let(read) }
        .addOnFailureListener { failed(it.message ?: "The scanner is unavailable.") }
}

/** When [at] was, as a person says it: "just now", "5 min. ago", "Yesterday". */
fun relative(at: Double): String =
    DateUtils.getRelativeTimeSpanString(at.toLong(), System.currentTimeMillis(), DateUtils.MINUTE_IN_MILLIS, DateUtils.FORMAT_ABBREV_RELATIVE).toString()

/** A page's icon: its emoji, else the page glyph. */
@Composable
fun PageIcon(icon: String?, size: Dp = Theme.iconMd, tint: Color = palette.contentSecondary) {
    if (icon.isNullOrEmpty()) {
        Glyph(Icon.page, size = size, tint = tint)
    } else {
        Box(Modifier.size(size), contentAlignment = Alignment.Center) {
            Text(icon, style = Type.label.copy(fontSize = Theme.sizeLabel * (size.value / 18f)))
        }
    }
}
