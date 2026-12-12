package dev.convex.embedded.notes

import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.layout.heightIn
import android.content.Context
import android.icu.text.RelativeDateTimeFormatter
import android.text.format.DateUtils
import androidx.annotation.DrawableRes
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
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
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.google.android.gms.common.moduleinstall.InstallStatusListener
import com.google.android.gms.common.moduleinstall.ModuleInstall
import com.google.android.gms.common.moduleinstall.ModuleInstallRequest
import com.google.android.gms.common.moduleinstall.ModuleInstallStatusUpdate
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
        Icon.unsettled -> R.drawable.ic_sync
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
fun Glyph(icon: Icon, modifier: Modifier = Modifier, size: Dp = Theme.iconXl, tint: Color = LocalContentColor.current, description: String? = null) {
    MaterialIcon(painterResource(icon.drawable), contentDescription = description, tint = tint, modifier = modifier.size(size))
}

/** A drawable glyph the map has no meaning for (the pen, the fingerprint, the menu). */
@Composable
fun Glyph(@DrawableRes drawable: Int, modifier: Modifier = Modifier, size: Dp = Theme.iconXl, tint: Color = LocalContentColor.current, description: String? = null) {
    MaterialIcon(painterResource(drawable), contentDescription = description, tint = tint, modifier = modifier.size(size))
}

/** Where the device's writes stand, said in words: no status colour, no glyph (`system.md`, Tokens). */
enum class Phase { Dialed, Synced, Unsettled, Offline, Outdated, Stopped }

fun phase(connection: Connection): Phase =
    when {
        connection.outdated -> Phase.Outdated
        connection.failure != null -> Phase.Stopped
        connection.link == Connection.Link.Online && connection.pending -> Phase.Unsettled
        connection.link == Connection.Link.Online -> Phase.Synced
        connection.link == Connection.Link.Offline -> Phase.Offline
        else -> Phase.Dialed
    }

/** The links the peer session holds, 0 while closed. */
fun links(session: SessionState): Int = (session as? SessionState.Open)?.links ?: 0

/** [count] [noun]s, as a person writes it: "1 edit", "3 edits". */
fun counted(count: Int, noun: String): String = "$count $noun${if (count == 1) "" else "s"}"

/**
 * The one line that says where this phone's writes stand, or null when there is nothing to say:
 * online and up to date, the screens stay quiet. What sync stopped by is [Stopped]'s, on a tap.
 */
fun standing(connection: Connection, session: SessionState): String? {
    val linked = links(session)
    val saved = if (connection.unsent > 0) "${counted(connection.unsent, "edit")} wait on this phone." else "Your edits are saved on this phone."
    val nearby = if (linked > 0) " ${if (linked == 1) "One of your devices is" else "$linked of your devices are"} connected directly." else ""
    return when (phase(connection)) {
        Phase.Outdated -> "Update to keep syncing. $saved"
        Phase.Stopped -> "Syncing stopped. $saved"
        Phase.Offline -> "Offline. $saved$nearby"
        Phase.Synced, Phase.Unsettled, Phase.Dialed -> nearby.trim().ifEmpty { null }
    }
}

/** Why sync stopped, in Material's alert dialog: what it keeps meanwhile, and the device's code under Details. */
@Composable
fun Stopped(failure: ClientException.EmbeddedException, unsent: Int, close: () -> Unit) {
    AlertDialog(
        onDismissRequest = close,
        title = { Text("Syncing stopped") },
        text = {
            Column {
                Text(
                    (if (unsent > 0) "${counted(unsent, "edit")} ${if (unsent == 1) "is" else "are"} saved on this phone. " else "") +
                        "You can keep writing. Sync starts again when the network returns or you reopen the app.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Details(failure.code.code)
            }
        },
        confirmButton = { TextButton(onClick = close) { Text("OK") } },
    )
}

/** A region with nothing in it yet: what it holds, and the one action that fills it. */
@Composable
fun Empty(title: String, line: String?, modifier: Modifier = Modifier, action: Pair<String, () -> Unit>? = null, failure: Failure? = null) {
    Column(modifier.fillMaxWidth().padding(horizontal = 24.dp, vertical = 32.dp)) {
        Text(title, style = MaterialTheme.typography.titleMedium, color = MaterialTheme.colorScheme.onSurface)
        if (line != null) {
            Spacer(Modifier.height(4.dp))
            Text(line, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        if (failure is Failure.Unsaid) Details(failure.code)
        action?.let { (label, run) ->
            Spacer(Modifier.height(20.dp))
            Primary(label, run, compact = true)
        }
    }
}

/** A region that failed to fill: what failed, and the code under Details when the demo has no words for it. */
@Composable
fun Empty(title: String, failure: Failure, modifier: Modifier = Modifier, action: Pair<String, () -> Unit>? = null) =
    Empty(title, failure.message, modifier, action, failure)

/** A region waiting on its query: one small native indicator, never a skeleton. */
@Composable
fun Waiting(modifier: Modifier = Modifier) {
    Box(modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
        CircularProgressIndicator(Modifier.size(24.dp), strokeWidth = 2.5.dp, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

/** The screen's one primary action: Material's filled button, 56 tall in a sheet or form, 40 on a card. */
@Composable
fun Primary(label: String, run: () -> Unit, modifier: Modifier = Modifier, icon: Int? = null, enabled: Boolean = true, compact: Boolean = false) {
    Button(
        onClick = run,
        enabled = enabled,
        contentPadding = PaddingValues(horizontal = if (compact) 20.dp else 24.dp),
        modifier = modifier.heightIn(min = if (compact) 40.dp else 56.dp),
    ) {
        icon?.let {
            Glyph(it, size = 22.dp)
            Spacer(Modifier.width(10.dp))
        }
        Text(label, style = if (compact) MaterialTheme.typography.labelLarge else MaterialTheme.typography.titleMedium)
    }
}

/** The way out beside a [Primary]: Material's outlined pill. */
@Composable
fun Secondary(label: String, run: () -> Unit, modifier: Modifier = Modifier) {
    OutlinedButton(onClick = run, modifier = modifier.heightIn(min = 56.dp)) {
        Text(label, style = MaterialTheme.typography.titleMedium, color = MaterialTheme.colorScheme.onSurface)
    }
}

/** A failure under what it is about: what happened and how to fix it, in the error colour. */
@Composable
fun ErrorText(failure: Failure, modifier: Modifier = Modifier) {
    Column(modifier) {
        Text(failure.message, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.error)
        if (failure is Failure.Unsaid) Details(failure.code)
    }
}

/** The code of a failure the demo has no words for, folded away until asked for. */
@Composable
fun Details(code: String?) {
    var open by remember { mutableStateOf(false) }
    TextButton(onClick = { open = !open }, contentPadding = PaddingValues(0.dp)) { Text(if (open) "Hide details" else "Details") }
    if (open) {
        Text(code ?: "No code", style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace), color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

/** Sealed content this device cannot open: why, in words, never a stand-in text. */
@Composable
fun SealedRow(locked: Boolean, forged: Boolean = false, modifier: Modifier = Modifier) {
    Text(
        when {
            forged -> "This page couldn’t be checked, so it isn’t shown. Whoever wrote it should write it again."
            locked -> "This page is sealed. Add this phone from one you already use to open it."
            else -> "This page is sealed, and its key hasn’t reached this phone yet. It opens when it arrives."
        },
        style = MaterialTheme.typography.bodyLarge,
        color = if (forged) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = modifier,
    )
}

/** A list's subheader in Material's style: sentence case, medium weight, graphite. */
@Composable
fun Subheader(label: String, modifier: Modifier = Modifier) {
    Text(
        label,
        style = MaterialTheme.typography.titleSmall,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, top = 20.dp, bottom = 4.dp),
    )
}

/**
 * A code as a QR in ink on paper, its finder patterns rounded; with [mark], that device's mark in
 * the middle, which the error correction of level H reads through. The text is carried as it is,
 * which `keys.unlock` reads back (`docs/spec/sync/keys.yaml`, Texts).
 */
@Composable
fun Qr(text: String, modifier: Modifier = Modifier, size: Dp = 240.dp, mark: String? = null) {
    val level = if (mark != null) ErrorCorrectionLevel.H else ErrorCorrectionLevel.M
    val matrix = remember(text, level) {
        runCatching { Encoder.encode(text, level, mapOf(EncodeHintType.CHARACTER_SET to "UTF-8")).matrix }.getOrNull()
    }
    // Ink on paper in either theme: many cameras fail to read a code with its contrast inverted.
    val ink = Theme.light.contentPrimary
    val paper = Theme.light.backgroundSecondary
    Box(modifier.size(size).background(paper, RoundedCornerShape(16.dp)).padding(12.dp), contentAlignment = Alignment.Center) {
        if (matrix == null) return@Box
        Canvas(Modifier.fillMaxSize().semantics { contentDescription = "Code to scan" }) {
            val count = matrix.width
            val cell = this.size.width / count
            val hole = if (mark != null) count * 0.30f else 0f
            fun finder(x: Int, y: Int) = (x < 7 && y < 7) || (x >= count - 7 && y < 7) || (x < 7 && y >= count - 7)
            fun cleared(x: Int, y: Int): Boolean {
                val dx = x + 0.5f - count / 2f
                val dy = y + 0.5f - count / 2f
                return hole > 0 && dx * dx + dy * dy < (hole / 2) * (hole / 2)
            }
            for (y in 0 until count) for (x in 0 until count) {
                if (matrix.get(x, y).toInt() != 1 || finder(x, y) || cleared(x, y)) continue
                drawRoundRect(ink, topLeft = Offset(x * cell + cell * 0.06f, y * cell + cell * 0.06f), size = Size(cell * 0.88f, cell * 0.88f), cornerRadius = CornerRadius(cell * 0.2f))
            }
            for ((fx, fy) in listOf(0 to 0, count - 7 to 0, 0 to count - 7)) {
                drawRoundRect(
                    ink,
                    topLeft = Offset(fx * cell + cell / 2, fy * cell + cell / 2),
                    size = Size(6 * cell, 6 * cell),
                    cornerRadius = CornerRadius(cell * 1.6f),
                    style = Stroke(cell),
                )
                drawRoundRect(ink, topLeft = Offset((fx + 2) * cell, (fy + 2) * cell), size = Size(3 * cell, 3 * cell), cornerRadius = CornerRadius(cell * 0.8f))
            }
        }
        if (mark != null) {
            Box(Modifier.size(size * 0.24f).background(paper, CircleShape).padding(6.dp)) { DeviceMark(mark, size * 0.24f - 12.dp) }
        }
    }
}

/** A link or recovery code in its four groups (7, 7, 6, 6), as `lib/devices.ts` writes it. */
fun codeGroups(code: String): String {
    val bare = code.filter { !it.isWhitespace() && it != '-' }.uppercase()
    if (bare.length != 26) return code
    return listOf(bare.substring(0, 7), bare.substring(7, 14), bare.substring(14, 20), bare.substring(20)).joinToString("-")
}

/** [text] cut into groups of [size], joined by [separator]: a fingerprint in fives. */
fun grouped(text: String, size: Int, separator: String): String = text.filter { !it.isWhitespace() && it != '-' }.chunked(size).joinToString(separator)

/**
 * Reads a code with the Google code scanner: no camera permission, the scan runs in Play
 * services' own screen. One scanner for every code: what the text is, the caller decides.
 *
 * Play services may download the scanner's module on first use, and its download sends no
 * failure while it waits; so the scan asks whether the module is installed, and if not, installs
 * it and says so in [told] until Play services' install ends it (null clears the notice).
 */
fun scan(context: Context, read: (String) -> Unit, told: (Notice?) -> Unit) {
    val options = GmsBarcodeScannerOptions.Builder().setBarcodeFormats(Barcode.FORMAT_QR_CODE).enableAutoZoom().build()
    val scanner = GmsBarcodeScanning.getClient(context, options)
    val installer = ModuleInstall.getClient(context)
    val failed = { told(Notice("The camera couldn’t start. Try again, or type the code instead.")) }
    val start = {
        scanner.startScan()
            .addOnSuccessListener { barcode -> barcode.rawValue?.let(read) }
            .addOnFailureListener { failed() }
    }
    val install = {
        val listener = object : InstallStatusListener {
            override fun onInstallStatusUpdated(update: ModuleInstallStatusUpdate) {
                when (update.installState) {
                    ModuleInstallStatusUpdate.InstallState.STATE_COMPLETED -> {
                        installer.unregisterListener(this)
                        told(null)
                        start()
                    }
                    ModuleInstallStatusUpdate.InstallState.STATE_FAILED, ModuleInstallStatusUpdate.InstallState.STATE_CANCELED -> {
                        installer.unregisterListener(this)
                        failed()
                    }
                }
            }
        }
        told(Notice("Getting the scanner ready", lasting = true))
        installer.installModules(ModuleInstallRequest.newBuilder().addApi(scanner).setListener(listener).build())
            .addOnSuccessListener { response ->
                if (response.areModulesAlreadyInstalled()) {
                    installer.unregisterListener(listener)
                    told(null)
                    start()
                }
            }
            .addOnFailureListener {
                installer.unregisterListener(listener)
                failed()
            }
    }
    installer.areModulesAvailable(scanner)
        .addOnSuccessListener { if (it.areModulesAvailable()) start() else install() }
        .addOnFailureListener { failed() }
}

/**
 * When [at] was, as a person says it: "now" under a minute, as on every client (DateUtils alone
 * says "0 minutes ago"), then "5 minutes ago", "Yesterday".
 */
fun relative(at: Double): String {
    val now = System.currentTimeMillis()
    if (now - at < DateUtils.MINUTE_IN_MILLIS) {
        return RelativeDateTimeFormatter.getInstance().format(RelativeDateTimeFormatter.Direction.PLAIN, RelativeDateTimeFormatter.AbsoluteUnit.NOW)
    }
    return DateUtils.getRelativeTimeSpanString(at.toLong(), now, DateUtils.MINUTE_IN_MILLIS).toString()
}

/** A page's icon, when it has one: its emoji at [size]. */
@Composable
fun PageIcon(icon: String?, size: Dp = 24.dp) {
    if (icon.isNullOrEmpty()) return
    Box(Modifier.sizeIn(minWidth = size, minHeight = size), contentAlignment = Alignment.Center) {
        Text(icon, style = MaterialTheme.typography.titleMedium.copy(fontSize = MaterialTheme.typography.titleMedium.fontSize * (size.value / 24f)))
    }
}
