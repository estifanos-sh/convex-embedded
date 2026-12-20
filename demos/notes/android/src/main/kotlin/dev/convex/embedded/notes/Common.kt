package dev.convex.embedded.notes

import android.content.ClipData
import android.content.Context
import android.icu.text.RelativeDateTimeFormatter
import android.text.format.DateUtils
import androidx.annotation.DrawableRes
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.ListItemColors
import androidx.compose.material3.ListItem
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon as MaterialIcon
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.ClipEntry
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
import sh.estifanos.convex.embedded.ClientException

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
        Icon.tag -> R.drawable.ic_sell
        Icon.heading1 -> R.drawable.ic_format_h1
        Icon.heading2 -> R.drawable.ic_format_h2
        Icon.heading3 -> R.drawable.ic_format_h3
    }

@Composable
fun Glyph(
    icon: Icon,
    modifier: Modifier = Modifier,
    size: Dp = Theme.iconXl,
    tint: Color = LocalContentColor.current,
    description: String? = null,
) {
    MaterialIcon(
        painterResource(icon.drawable),
        contentDescription = description,
        tint = tint,
        modifier = modifier.size(size),
    )
}

@Composable
fun Glyph(
    @DrawableRes drawable: Int,
    modifier: Modifier = Modifier,
    size: Dp = Theme.iconXl,
    tint: Color = LocalContentColor.current,
    description: String? = null,
) {
    MaterialIcon(
        painterResource(drawable),
        contentDescription = description,
        tint = tint,
        modifier = modifier.size(size),
    )
}

fun counted(count: Int, noun: String): String = "$count $noun${if (count == 1) "" else "s"}"

/**
 * Where sync stands, in the state alone: never a count, which rises and falls with every
 * keystroke and would rewrap the line (Devices says how many edits wait).
 */
fun standing(sync: SyncState): String? {
    val saved = "Edits stay on this phone until they send."
    val nearby = if (sync.peers > 0) " Linked directly to your devices." else ""
    return when (sync) {
        is SyncState.Outdated -> "Update required to sync. $saved"
        is SyncState.Stopped -> "Syncing paused. $saved"
        is SyncState.Offline -> "Offline. $saved$nearby"
        is SyncState.Unsigned -> "Waiting to sign in. $saved"
        is SyncState.Online, is SyncState.Dialed -> nearby.trim().ifEmpty { null }
    }
}

@Composable
fun StoppedDialog(failure: ClientException.EmbeddedException, unsent: Int, close: () -> Unit) {
    AlertDialog(
        onDismissRequest = close,
        title = { Text("Syncing paused") },
        text = {
            Column {
                Text(
                    (if (unsent > 0) "${counted(unsent, "edit")} saved on this phone. " else "") +
                        "You can keep writing. Sync starts again when you reopen the app and it signs you in.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Details(failure.code.code)
            }
        },
        confirmButton = { TextButton(onClick = close) { Text("OK") } },
    )
}

@Composable
fun Empty(
    title: String,
    line: String?,
    modifier: Modifier = Modifier,
    action: Pair<String, () -> Unit>? = null,
    code: String? = null,
) {
    Column(modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 28.dp)) {
        Text(title, style = MaterialTheme.typography.titleMedium, color = MaterialTheme.colorScheme.onSurface)
        if (line != null) {
            Spacer(Modifier.height(4.dp))
            Text(line, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        if (code != null) Details(code)
        action?.let { (label, run) ->
            Spacer(Modifier.height(16.dp))
            Primary(label, run, compact = true)
        }
    }
}

@Composable
fun Empty(
    title: String,
    failure: Failure,
    modifier: Modifier = Modifier,
    action: Pair<String, () -> Unit>? = null,
) = Empty(
    title = title,
    line = failure.message,
    modifier = modifier,
    action = action,
    code = if (failure is Failure.Unsaid) failure.code else null,
)

@Composable
fun Waiting(modifier: Modifier = Modifier) {
    Box(modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
        CircularProgressIndicator(
            Modifier.size(24.dp),
            strokeWidth = 2.5.dp,
            color = MaterialTheme.colorScheme.primary,
        )
    }
}

/**
 * What closes a paginated list while a page is `ahead`: reads the next page once the lazy list
 * composes it, as it scrolls into view, and shows that read while it loads. Keyed by the pages
 * answered, so it reads again after each page, an empty one too, while the list still ends on screen.
 */
@Composable
fun Further(pages: Int, tail: PagesState.Tail, load: () -> Unit) {
    LaunchedEffect(pages, tail) { if (tail == PagesState.Tail.CanLoadMore) load() }
    Waiting(Modifier.height(56.dp))
}

/** A row's colours inside a card. */
@Composable
fun cardItemColors(): ListItemColors = ListItemDefaults.colors(containerColor = MaterialTheme.colorScheme.surfaceContainerLow)

/**
 * The row that closes a list nested inside another, where no scroll reaches its end: `label` to
 * press while a page is left to read, what is happening while it loads, and a retry after it
 * failed; nothing once every page is read.
 */
@Composable
fun MoreRow(label: String, pages: Pages<*>, colors: ListItemColors, modifier: Modifier = Modifier) {
    val state by pages.state.collectAsStateWithLifecycle()
    val (text, press) = when (val tail = (state as? PagesState.Loaded)?.tail) {
        null, PagesState.Tail.Exhausted -> return
        PagesState.Tail.CanLoadMore -> label to pages::loadMore
        PagesState.Tail.LoadingMore -> "Loading…" to null
        is PagesState.Tail.FailedMore -> "${tail.failure.message} Try again." to pages::reopen
    }
    ListItem(
        content = { Text(text, style = MaterialTheme.typography.bodyLarge, color = MaterialTheme.colorScheme.onSurfaceVariant) },
        colors = colors,
        modifier = if (press == null) modifier else modifier.clickable(onClick = press),
    )
}

@Composable
fun Primary(
    label: String,
    run: () -> Unit,
    modifier: Modifier = Modifier,
    icon: Int? = null,
    enabled: Boolean = true,
    compact: Boolean = false,
) {
    Button(
        onClick = run,
        enabled = enabled,
        shape = MaterialTheme.shapes.medium,
        contentPadding = PaddingValues(horizontal = if (compact) 18.dp else 24.dp),
        modifier = modifier.heightIn(min = if (compact) 40.dp else 52.dp),
    ) {
        icon?.let {
            Glyph(it, size = 20.dp)
            Spacer(Modifier.width(8.dp))
        }
        Text(label, style = if (compact) MaterialTheme.typography.labelLarge else MaterialTheme.typography.titleSmall)
    }
}

@Composable
fun Secondary(label: String, run: () -> Unit, modifier: Modifier = Modifier) {
    OutlinedButton(
        onClick = run,
        shape = MaterialTheme.shapes.medium,
        modifier = modifier.heightIn(min = 52.dp),
    ) {
        Text(label, style = MaterialTheme.typography.titleSmall, color = MaterialTheme.colorScheme.onSurface)
    }
}

@Composable
fun ErrorText(failure: Failure, modifier: Modifier = Modifier) {
    Column(modifier) {
        Text(failure.message, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.error)
        if (failure is Failure.Unsaid) Details(failure.code)
    }
}

/** `text` as the clipboard holds plain text. */
fun plainClip(text: String): ClipEntry = ClipEntry(ClipData.newPlainText(null, text))

@Composable
fun Details(code: String?) {
    var open by remember { mutableStateOf(false) }
    TextButton(onClick = { open = !open }, contentPadding = PaddingValues(0.dp)) {
        Text(if (open) "Hide details" else "Details")
    }
    if (open) {
        Text(
            code ?: "No code",
            style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

@Composable
fun SealedRow(kind: SealedKind, modifier: Modifier = Modifier) {
    Text(
        when (kind) {
            SealedKind.Forged -> "This page couldn’t be verified, so it isn’t shown."
            SealedKind.LockedDevice -> "This page is sealed. Add this phone from a device you already use."
            SealedKind.WaitingForKey -> "This page is sealed. Its key hasn’t reached this phone yet."
        },
        style = MaterialTheme.typography.bodyLarge,
        color = if (kind == SealedKind.Forged) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = modifier,
    )
}

@Composable
fun SectionLabel(label: String, modifier: Modifier = Modifier) {
    Text(
        label,
        style = MaterialTheme.typography.labelLarge,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = modifier.fillMaxWidth().padding(start = 20.dp, end = 20.dp, top = 20.dp, bottom = 8.dp),
    )
}

@Composable
fun SectionCard(modifier: Modifier = Modifier, content: @Composable ColumnScope.() -> Unit) {
    Surface(
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        shape = RoundedCornerShape(16.dp),
        modifier = modifier.fillMaxWidth().padding(horizontal = 16.dp).clip(RoundedCornerShape(16.dp)),
    ) {
        Column(content = content)
    }
}

/**
 * Row `index` of `count` in a card a lazy list lays one row an item, so only the rows on screen
 * compose: its first row rounds the card's top and its last its bottom.
 */
@Composable
fun CardSlice(index: Int, count: Int, modifier: Modifier = Modifier, content: @Composable ColumnScope.() -> Unit) {
    val top = if (index == 0) 16.dp else 0.dp
    val bottom = if (index == count - 1) 16.dp else 0.dp
    val shape = RoundedCornerShape(topStart = top, topEnd = top, bottomStart = bottom, bottomEnd = bottom)
    Surface(
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        shape = shape,
        modifier = modifier.fillMaxWidth().padding(horizontal = 16.dp).clip(shape),
    ) {
        Column(content = content)
    }
}

@Composable
fun Qr(text: String, modifier: Modifier = Modifier, size: Dp = 240.dp, mark: String? = null) {
    val level = if (mark != null) ErrorCorrectionLevel.H else ErrorCorrectionLevel.M
    val matrix = remember(text, level) {
        runCatching { Encoder.encode(text, level, mapOf(EncodeHintType.CHARACTER_SET to "UTF-8")).matrix }.getOrNull()
    }
    val ink = Theme.light.contentPrimary
    val paper = Theme.light.backgroundSecondary
    Box(
        modifier.size(size).background(paper, RoundedCornerShape(16.dp)).padding(12.dp),
        contentAlignment = Alignment.Center,
    ) {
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
                drawRoundRect(
                    ink,
                    topLeft = Offset(x * cell + cell * 0.06f, y * cell + cell * 0.06f),
                    size = Size(cell * 0.88f, cell * 0.88f),
                    cornerRadius = CornerRadius(cell * 0.2f),
                )
            }
            for ((fx, fy) in listOf(0 to 0, count - 7 to 0, 0 to count - 7)) {
                drawRoundRect(
                    ink,
                    topLeft = Offset(fx * cell + cell / 2, fy * cell + cell / 2),
                    size = Size(6 * cell, 6 * cell),
                    cornerRadius = CornerRadius(cell * 1.6f),
                    style = Stroke(cell),
                )
                drawRoundRect(
                    ink,
                    topLeft = Offset((fx + 2) * cell, (fy + 2) * cell),
                    size = Size(3 * cell, 3 * cell),
                    cornerRadius = CornerRadius(cell * 0.8f),
                )
            }
        }
        if (mark != null) {
            Box(Modifier.size(size * 0.24f).background(paper, CircleShape).padding(6.dp)) {
                DeviceMark(mark, size * 0.24f - 12.dp)
            }
        }
    }
}

fun codeGroups(code: String): String {
    val bare = code.filter { !it.isWhitespace() && it != '-' }.uppercase()
    if (bare.length != 26) return code
    return listOf(bare.substring(0, 7), bare.substring(7, 14), bare.substring(14, 20), bare.substring(20)).joinToString("-")
}

fun grouped(text: String, size: Int, separator: String): String =
    text.filter { !it.isWhitespace() && it != '-' }.chunked(size).joinToString(separator)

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
                    ModuleInstallStatusUpdate.InstallState.STATE_FAILED,
                    ModuleInstallStatusUpdate.InstallState.STATE_CANCELED,
                    -> {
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

fun relative(at: Double): String {
    val now = System.currentTimeMillis()
    if (now - at < DateUtils.MINUTE_IN_MILLIS) {
        return RelativeDateTimeFormatter.getInstance().format(
            RelativeDateTimeFormatter.Direction.PLAIN,
            RelativeDateTimeFormatter.AbsoluteUnit.NOW,
        )
    }
    return DateUtils.getRelativeTimeSpanString(at.toLong(), now, DateUtils.MINUTE_IN_MILLIS).toString()
}

@Composable
fun PageIcon(icon: String?, size: Dp = 22.dp, fallbackGlyph: Boolean = false) {
    if (!icon.isNullOrEmpty()) {
        Box(Modifier.sizeIn(minWidth = size, minHeight = size), contentAlignment = Alignment.Center) {
            Text(
                icon,
                style = MaterialTheme.typography.titleMedium.copy(
                    fontSize = MaterialTheme.typography.titleMedium.fontSize * (size.value / 24f),
                ),
            )
        }
    } else if (fallbackGlyph) {
        Box(Modifier.size(size), contentAlignment = Alignment.Center) {
            Glyph(Icon.page, size = 18.dp, tint = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}
