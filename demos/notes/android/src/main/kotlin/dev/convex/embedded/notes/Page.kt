package dev.convex.embedded.notes

import android.content.Context
import android.graphics.BitmapFactory
import android.graphics.ImageDecoder
import android.net.Uri
import android.os.Build
import android.provider.OpenableColumns
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.core.animateIntAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.input.OutputTransformation
import androidx.compose.foundation.text.input.TextFieldDecorator
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.FloatingToolbarDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.HorizontalFloatingToolbar
import androidx.compose.material3.IconButton
import androidx.compose.material3.IconToggleButton
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.VerticalDivider
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.structuralEqualityPolicy
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.zIndex
import androidx.core.content.FileProvider
import java.io.File
import java.nio.ByteBuffer
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive

/**
 * One page (§8.2 Page): the top bar with the breadcrumb and Share, Favorite, History and more;
 * then the column (720 at most, 32 margins, 16 on a phone) of icon, title, properties and blocks.
 * Loading until the row and every block are here; a sealed page this device cannot open says so.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun PageScreen(workspace: Workspace, page: PageModel, wide: Boolean) {
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    val pick = rememberLauncherForActivityResult(ActivityResultContracts.PickVisualMedia()) { uri ->
        if (uri != null) scope.launch { picked(context, uri)?.let { page.body.image(it.bytes, it.preview, it.name, it.type) } }
    }
    val photo = remember { camera(context) }
    val shoot = rememberLauncherForActivityResult(ActivityResultContracts.TakePicture()) { taken ->
        if (taken) scope.launch { picked(context, photo)?.let { page.body.image(it.bytes, it.preview, "Photo ${STAMP.format(Date())}.jpg", it.type) } }
    }
    val images = Images(
        pick = { pick.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly)) },
        shoot = { shoot.launch(photo) },
        // A private space's image is sealed through an upload URL, which needs the deployment;
        // this demo stores images in shared spaces only.
        enabled = !page.private,
    )
    val bottom = WindowInsets.ime.union(WindowInsets.navigationBars)
    Column(Modifier.fillMaxSize()) {
        PageBar(workspace, page, wide)
        page.preview?.let { Previewing(page, it) }
        Box(Modifier.weight(1f).fillMaxWidth()) {
            when {
                page.forged -> Centered { SealedRow(locked = false, forged = true) }
                page.sealed -> Centered { SealedRow(locked = workspace.locked) }
                page.unavailable != null -> Empty(Icon.refused, "This page is unavailable", page.unavailable.orEmpty(), action = "Try again" to page::reopen)
                page.loaded -> Editor(page, wide)
                else -> Waiting()
            }
            val bar = Modifier.align(Alignment.BottomCenter).windowInsetsPadding(bottom).padding(bottom = 16.dp)
            val focused = page.body.focused?.let(page.body::block)
            when {
                page.body.selected.isNotEmpty() -> SelectionBar(page.body, bar)
                focused != null -> FormatBar(page.body, focused, images, bar)
            }
        }
    }
    if (!wide && page.panel != null) {
        val sheet = rememberModalBottomSheetState(skipPartiallyExpanded = false)
        ModalBottomSheet(onDismissRequest = { page.panel = null }, sheetState = sheet, containerColor = palette.backgroundPrimary) {
            Box(Modifier.fillMaxWidth().height(560.dp)) { Panel(workspace, page) }
        }
    }
    if (page.sharing) ShareSheet(workspace, page.space) { page.sharing = false }
}

@Composable
private fun Centered(content: @Composable () -> Unit) {
    Box(Modifier.fillMaxSize().padding(Theme.spaceXxl), contentAlignment = Alignment.TopCenter) {
        Box(Modifier.widthIn(max = Theme.layoutColumn).padding(top = Theme.spaceXxl)) { content() }
    }
}

/**
 * The page's top bar: wide, the breadcrumb (space › parent › page); compact, back and the
 * title. Share stays; Favorite, History and the rest fold into the menu on a phone.
 */
@Composable
private fun PageBar(workspace: Workspace, page: PageModel, wide: Boolean) {
    val scope = rememberCoroutineScope()
    var menu by remember { mutableStateOf(false) }
    var trashing by remember { mutableStateOf(false) }
    val entry = workspace.entry(page.space)
    val pinned = page.id in workspace.pinned
    val editor = entry?.member?.role != "viewer"
    Row(
        Modifier.fillMaxWidth().windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Top + WindowInsetsSides.Horizontal))
            .height(if (wide) 52.dp else 56.dp).padding(horizontal = if (wide) 12.dp else 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (!wide) {
            IconButton(onClick = workspace::back) { Glyph(Icon.back, description = "Back", tint = palette.contentPrimary) }
        }
        val crumbs = buildList {
            entry?.let { add(workspace.name(it).ifEmpty { if (it.space.private) "Private space" else "Untitled space" }) }
            if (entry != null) {
                val tree = workspace.space(page.space).tree(entry)
                val names = workspace.space(page.space).pages.results.associate { it.id to it.name }
                for (parent in tree.path(page.id)) add(names[parent].orEmpty().ifEmpty { "Untitled" })
            }
            add(page.title.draft.ifEmpty { "Untitled" })
        }
        Row(Modifier.weight(1f).padding(start = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            if (page.private) Glyph(Icon.locked, size = Theme.iconSm, tint = palette.contentTertiary, modifier = Modifier.padding(end = 6.dp))
            Text(
                if (wide) crumbs.joinToString("  ›  ") else crumbs.last(),
                style = if (wide) Type.label else Type.headline,
                color = if (wide) palette.contentSecondary else palette.contentPrimary,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        if (page.saving) Glyph(Icon.syncing, size = Theme.iconSm, tint = palette.statusSyncing, modifier = Modifier.padding(horizontal = 6.dp))
        TextButton(onClick = { page.sharing = true }) {
            Glyph(if (page.private) Icon.locked else Icon.shared, size = Theme.iconMd, tint = palette.contentPrimary)
            Spacer(Modifier.width(6.dp))
            Text("Share", style = Type.label, color = palette.contentPrimary)
        }
        if (wide) {
            IconButton(onClick = { scope.launch { workspace.pin(page.id) } }) {
                Glyph(if (pinned) Icon.favorited else Icon.favorite, tint = if (pinned) palette.stripeYellow else palette.contentSecondary, description = if (pinned) "Remove from favorites" else "Add to favorites")
            }
            IconButton(onClick = { page.panel = if (page.panel == PageModel.Panel.History) null else PageModel.Panel.History }) {
                Glyph(Icon.history, tint = if (page.panel == PageModel.Panel.History) palette.accentBase else palette.contentSecondary, description = "History")
            }
            IconButton(onClick = { if (page.panel == PageModel.Panel.Comments) page.panel = null else page.openComments() }) {
                Glyph(Icon.comment, tint = if (page.panel == PageModel.Panel.Comments) palette.accentBase else palette.contentSecondary, description = "Comments")
            }
        }
        Box {
            IconButton(onClick = { menu = true }) { Glyph(Icon.more, tint = palette.contentSecondary, description = "More") }
            DropdownMenu(expanded = menu, onDismissRequest = { menu = false }, shape = RoundedCornerShape(Theme.radiusSmall)) {
                if (!wide) {
                    DropdownMenuItem(text = { Text(if (pinned) "Remove from favorites" else "Add to favorites") }, leadingIcon = { Glyph(if (pinned) Icon.favorited else Icon.favorite) }, onClick = {
                        menu = false
                        scope.launch { workspace.pin(page.id) }
                    })
                    DropdownMenuItem(text = { Text("History") }, leadingIcon = { Glyph(Icon.history) }, onClick = {
                        menu = false
                        page.panel = PageModel.Panel.History
                    })
                    DropdownMenuItem(text = { Text("Comments") }, leadingIcon = { Glyph(Icon.comment) }, onClick = {
                        menu = false
                        page.openComments()
                    })
                }
                DropdownMenuItem(text = { Text("Take a savepoint") }, leadingIcon = { Glyph(R.drawable.ic_bookmark) }, onClick = {
                    menu = false
                    scope.launch {
                        page.savepoint()
                        workspace.notice = Notice("Savepoint taken")
                    }
                })
                if (editor) {
                    DropdownMenuItem(text = { Text(if (page.locked) "Unlock page" else "Lock page") }, leadingIcon = { Glyph(if (page.locked) R.drawable.ic_lock_open else R.drawable.ic_lock) }, onClick = {
                        menu = false
                        scope.launch { page.lock(!page.locked) }
                    })
                    if (entry?.space?.home != page.id) {
                        DropdownMenuItem(text = { Text("Move to Trash", color = palette.contentError) }, leadingIcon = { Glyph(Icon.trash, tint = palette.contentError) }, onClick = {
                            menu = false
                            trashing = true
                        })
                    }
                }
            }
        }
    }
    HorizontalDivider(color = palette.lineWhisper)
    if (trashing) {
        AlertDialog(
            onDismissRequest = { trashing = false },
            title = { Text("Move this page to Trash?", style = Type.title) },
            text = { Text("“${page.title.draft.ifEmpty { "Untitled" }}” and its subpages move to Trash, where they can be restored.", style = Type.body) },
            confirmButton = {
                TextButton(onClick = {
                    trashing = false
                    scope.launch { workspace.trashPage(page.id) }
                }) { Text("Move to Trash", color = palette.contentError) }
            },
            dismissButton = { TextButton(onClick = { trashing = false }) { Text("Cancel") } },
        )
    }
}

/** The banner over a revision History previews in the canvas, read only (§8.2 History). */
@Composable
private fun Previewing(page: PageModel, revision: Revision) {
    val scope = rememberCoroutineScope()
    Surface(color = if (revision.origin == "rejected") palette.statusBackgroundRejected else palette.backgroundSelected) {
        Column(Modifier.fillMaxWidth().padding(horizontal = Theme.spaceLg, vertical = 10.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text("Viewing ${TIME.format(Date(revision.createdAt.toLong()))}", style = Type.label, color = palette.contentPrimary, modifier = Modifier.weight(1f))
                TextButton(onClick = { scope.launch { page.restore(revision) } }) { Text("Restore") }
                IconButton(onClick = { page.preview = null }) { Glyph(Icon.close, size = Theme.iconMd, description = "Close") }
            }
            val fields = revision.value as? JsonObject
            val title = (fields?.get("sealed") ?: fields?.get("title")) as? JsonPrimitive
            title?.takeIf { it.isString }?.let { Text("Title: “${it.content.ifEmpty { "Untitled" }}”", style = Type.footnote, color = palette.contentSecondary) }
            if (revision.origin == "rejected") Text("Refused: ${revision.reason()}", style = Type.footnote, color = palette.statusRejected)
        }
    }
}

/**
 * The page's column: the icon, the title in display, the properties row, then each block in its
 * own field. A block lifts on a long press to move it.
 */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun Editor(page: PageModel, wide: Boolean) {
    val body = page.body
    val shown = palette
    LaunchedEffect(shown) { body.styles = Styles(shown) }
    val list = rememberLazyListState()
    val lifted = RoundedCornerShape(Theme.radiusMedium)
    val dragged = remember { mutableFloatStateOf(0f) }
    val head = 3
    val pending = body.uploads.groupBy { it.after }
    val start = head + (pending[null]?.size ?: 0)
    val margin = if (wide) Theme.spaceXxxl else Theme.spaceLg
    val lift by remember(body, list, start) {
        derivedStateOf(structuralEqualityPolicy()) {
            val id = body.dragging ?: return@derivedStateOf null
            val from = body.entries.indexOfFirst { it.id == id }
            val items = list.layoutInfo.visibleItemsInfo
            val held = items.firstOrNull { it.index == start + from } ?: return@derivedStateOf null
            val center = held.offset + held.size / 2 + dragged.floatValue
            val others = items.filter { it.index >= start && it.index < start + body.entries.size && it.index != held.index }
            val above = others.lastOrNull { it.offset + it.size / 2 < center }?.index
                ?: (minOf(held.index, others.firstOrNull()?.index ?: held.index) - 1)
            Lift(from, held.size, above - start)
        }
    }
    val lifting = remember(body) {
        { id: String, first: Boolean, delta: Float ->
            if (first) {
                body.dragging = id
                dragged.floatValue = delta
            } else {
                dragged.floatValue += delta
            }
        }
    }
    val dropping = remember(body, list, start) {
        { id: String ->
            lift?.let { lift ->
                if (body.dragging == id && lift.above != lift.from - 1) {
                    body.move(id, body.entries.getOrNull(lift.above), body.entries.getOrNull(lift.above + 1))
                }
            }
            body.dragging = null
            dragged.floatValue = 0f
        }
    }
    LaunchedEffect(body.focus) {
        val target = body.focus ?: return@LaunchedEffect
        val at = body.entries.indexOfFirst { it.id == target.id }
        if (at >= 0 && list.layoutInfo.visibleItemsInfo.none { it.key == body.key(target.id) }) list.scrollToItem(at + start)
    }
    Box(Modifier.fillMaxSize(), contentAlignment = Alignment.TopCenter) {
        LazyColumn(
            state = list,
            modifier = Modifier.widthIn(max = Theme.layoutColumn + margin * 2).fillMaxSize()
                .windowInsetsPadding(WindowInsets.ime.union(WindowInsets.navigationBars)),
        ) {
            item(key = "head", contentType = "head") {
                Column(Modifier.padding(horizontal = margin).padding(top = if (wide) 48.dp else Theme.spaceXxl)) {
                    PageIconPicker(page)
                    Spacer(Modifier.height(Theme.spaceMd))
                    LeadField(page)
                }
            }
            item(key = "properties", contentType = "properties") {
                Properties(page, Modifier.padding(horizontal = margin).padding(top = Theme.spaceMd))
            }
            item(key = "space", contentType = "space") {
                Column(Modifier.padding(horizontal = margin)) {
                    page.failure?.let { ErrorBanner(it, Modifier.padding(top = Theme.spaceMd)) }
                    Spacer(Modifier.height(Theme.spaceXxl))
                }
            }
            pending[null]?.let { uploads -> items(uploads, key = { it.token }) { UploadItem(it, 0) } }
            itemsIndexed(body.entries, key = { _, entry -> body.key(entry.id) }, contentType = { _, entry -> body.block(entry.id)?.row?.let { row -> if (row.line) "text" else row.type } ?: "text" }) { index, entry ->
                if (body.leads(entry.id)) {
                    pending[entry.id]?.forEach { UploadItem(it, entry.depth) }
                    return@itemsIndexed
                }
                val moving = body.dragging == entry.id
                val shift = lift?.let { lift ->
                    when {
                        index > lift.from && index <= lift.above -> -lift.size
                        index < lift.from && index > lift.above -> lift.size
                        else -> 0
                    }
                } ?: 0
                val parted by animateIntAsState(shift, label = "parted")
                BlockItem(
                    body = body,
                    entry = entry,
                    dragging = if (moving) dragged.floatValue else 0f,
                    lift = lifting,
                    drop = dropping,
                    modifier = Modifier
                        .padding(horizontal = margin - Theme.layoutGutter.coerceAtMost(margin))
                        .zIndex(if (moving) 1f else 0f)
                        .graphicsLayer {
                            translationY = if (moving) dragged.floatValue else parted.toFloat()
                            shadowElevation = if (moving) Theme.elevationE2Blur.toPx() else 0f
                            shape = lifted
                        }
                        .background(if (moving) palette.backgroundPrimary else Color.Transparent, lifted)
                        .then(if (moving) Modifier else Modifier.animateItem()),
                )
                pending[entry.id]?.forEach { UploadItem(it, entry.depth) }
            }
            item(key = "end", contentType = "end") {
                Column(Modifier.padding(horizontal = margin).padding(bottom = 120.dp)) { BodyEnd(body) }
            }
        }
    }
}

/** The page's icon: its emoji at 48, chosen from a short set or removed. */
@Composable
private fun PageIconPicker(page: PageModel) {
    val scope = rememberCoroutineScope()
    var open by remember { mutableStateOf(false) }
    val icon = page.row?.icon
    Box {
        Box(
            Modifier.clip(RoundedCornerShape(Theme.radiusSmall)).clickable { open = true }.padding(4.dp),
            contentAlignment = Alignment.Center,
        ) {
            if (icon.isNullOrEmpty()) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Glyph(Icon.reaction, size = Theme.iconMd, tint = palette.contentTertiary)
                    Spacer(Modifier.width(6.dp))
                    Text("Add icon", style = Type.label, color = palette.contentTertiary)
                }
            } else {
                Text(icon, style = Type.display.copy(fontSize = Type.display.fontSize * 1.5f))
            }
        }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }, shape = RoundedCornerShape(Theme.radiusSmall)) {
            Column(Modifier.padding(horizontal = 8.dp).width(232.dp)) {
                for (row in EMOJI.chunked(6)) {
                    Row {
                        for (emoji in row) {
                            Box(
                                Modifier.size(38.dp).clip(RoundedCornerShape(Theme.radiusSmall)).clickable {
                                    open = false
                                    scope.launch { page.icon(emoji) }
                                },
                                contentAlignment = Alignment.Center,
                            ) { Text(emoji, style = Type.title) }
                        }
                    }
                }
            }
            if (!icon.isNullOrEmpty()) {
                DropdownMenuItem(text = { Text("Remove icon") }, onClick = {
                    open = false
                    scope.launch { page.icon(null) }
                })
            }
        }
    }
}

/**
 * The title and the head, the page's first paragraph, as one field ([Body.lead]): the first line
 * in display type, the second as body text. Enter types a line break into it, as Apple Notes does.
 */
@Composable
private fun LeadField(page: PageModel) {
    val body = page.body
    val requester = remember { FocusRequester() }
    val heading = Type.display.copy(color = palette.contentPrimary)
    val prose = proseOf(null)
    val output = remember(heading, prose) {
        OutputTransformation {
            val text = asCharSequence()
            val end = text.indexOf('\n').let { if (it < 0) text.length else it }
            if (end > 0) {
                addStyle(heading.toSpanStyle(), 0, end)
                addStyle(heading.toParagraphStyle(), 0, end)
            }
            if (end + 1 < text.length) addStyle(prose.toParagraphStyle(), end + 1, text.length)
        }
    }
    val leading = body.leading
    LaunchedEffect(leading) {
        val at = leading ?: return@LaunchedEffect
        val length = body.lead.text.length
        body.lead.edit { selection = TextRange(minOf(at.start, length), minOf(at.end, length)) }
        requester.requestFocus()
        body.leading = null
    }
    BasicTextField(
        state = body.lead,
        inputTransformation = body.leadInput,
        outputTransformation = output,
        textStyle = prose.copy(lineHeight = TextUnit.Unspecified),
        cursorBrush = SolidColor(palette.accentBase),
        decorator = TextFieldDecorator { inner ->
            Box {
                if (body.lead.text.isEmpty()) Text("Untitled", style = heading, color = palette.contentTertiary)
                inner()
            }
        },
        modifier = Modifier.fillMaxWidth().focusRequester(requester).semantics { contentDescription = "Page title" },
    )
}

/** The properties row: tags as `wash` chips, a lock badge, a private badge. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Properties(page: PageModel, modifier: Modifier) {
    val scope = rememberCoroutineScope()
    var adding by remember { mutableStateOf(false) }
    val meta = page.meta
    FlowRow(modifier, horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        if (page.private) Chip(Icon.sealed, "Encrypted", palette.statusBackgroundSealed, palette.statusSealed)
        if (page.locked) Chip(Icon.locked, "Locked", palette.statusBackgroundOffline, palette.contentSecondary)
        for ((index, tag) in (meta?.tags ?: emptyList()).withIndex()) {
            val wash = WASHES[index % WASHES.size](palette)
            Chip(null, tag, wash, palette.contentPrimary) { scope.launch { page.tag(tag, false) } }
        }
        Surface(
            color = Color.Transparent,
            shape = RoundedCornerShape(Theme.radiusPill),
            modifier = Modifier.clip(RoundedCornerShape(Theme.radiusPill)).clickable { adding = true },
        ) {
            Row(Modifier.padding(horizontal = 10.dp, vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                Glyph(Icon.new, size = Theme.iconSm, tint = palette.contentTertiary)
                Spacer(Modifier.width(4.dp))
                Text("Add tag", style = Type.caption, color = palette.contentTertiary)
            }
        }
    }
    if (adding) {
        var tag by remember { mutableStateOf("") }
        AlertDialog(
            onDismissRequest = { adding = false },
            title = { Text("Add tag", style = Type.title) },
            text = { OutlinedTextField(value = tag, onValueChange = { tag = it }, singleLine = true, modifier = Modifier.fillMaxWidth()) },
            confirmButton = {
                TextButton(onClick = {
                    adding = false
                    scope.launch { page.tag(tag.trim(), true) }
                }, enabled = tag.isNotBlank()) { Text("Add") }
            },
            dismissButton = { TextButton(onClick = { adding = false }) { Text("Cancel") } },
        )
    }
}

@Composable
private fun Chip(icon: Icon?, label: String, fill: Color, tint: Color, remove: (() -> Unit)? = null) {
    Surface(color = fill, shape = RoundedCornerShape(Theme.radiusPill)) {
        Row(Modifier.padding(start = 10.dp, end = if (remove != null) 4.dp else 10.dp, top = 4.dp, bottom = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            icon?.let {
                Glyph(it, size = 14.dp, tint = tint)
                Spacer(Modifier.width(4.dp))
            }
            Text(label, style = Type.caption, color = tint)
            remove?.let {
                Box(Modifier.padding(start = 2.dp).size(18.dp).clip(RoundedCornerShape(Theme.radiusPill)).clickable(onClick = it), contentAlignment = Alignment.Center) {
                    Glyph(Icon.close, size = 12.dp, tint = palette.contentTertiary, description = "Remove $label")
                }
            }
        }
    }
}

/** The inspector beside a wide canvas: History or Comments. */
@Composable
fun Inspector(workspace: Workspace, page: PageModel, modifier: Modifier) {
    Column(modifier.background(palette.backgroundPrimary)) { Panel(workspace, page) }
}

@Composable
private fun Panel(workspace: Workspace, page: PageModel) {
    Column(Modifier.fillMaxSize()) {
        Row(Modifier.fillMaxWidth().height(52.dp).padding(start = Theme.spaceLg, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(if (page.panel == PageModel.Panel.Comments) "Comments" else "History", style = Type.headline, color = palette.contentPrimary, modifier = Modifier.weight(1f))
            IconButton(onClick = { page.panel = null }) { Glyph(Icon.close, size = Theme.iconMd, description = "Close", tint = palette.contentSecondary) }
        }
        HorizontalDivider(color = palette.lineWhisper)
        when (page.panel) {
            PageModel.Panel.Comments -> Comments(workspace, page)
            else -> History(page)
        }
    }
}

/**
 * The page's timeline: savepoints and refused writes, newest first. Selecting one previews it in
 * the canvas; a refused one says why.
 */
@Composable
private fun History(page: PageModel) {
    val scope = rememberCoroutineScope()
    when (val state = page.revisions.state) {
        Live.State.Loading -> Waiting()
        is Live.State.Failed -> Box(Modifier.padding(Theme.spaceLg)) { ErrorBanner(state.message) }
        is Live.State.Ready -> {
            val revisions = state.value.page.filter { it.status == "retained" }.sortedByDescending { it.createdAt }
            Column(Modifier.fillMaxSize()) {
                if (revisions.isEmpty()) {
                    Box(Modifier.weight(1f)) {
                        Empty(Icon.history, "No history yet", "Savepoints you take and edits that were refused show here.", action = "Take a savepoint" to { scope.launch { page.savepoint() } })
                    }
                } else {
                    LazyColumn(Modifier.weight(1f).padding(horizontal = 8.dp, vertical = 8.dp)) {
                        items(revisions, key = { it.revId }) { revision ->
                            TimelineRow(revision, selected = page.preview?.revId == revision.revId) { page.preview = revision }
                        }
                    }
                    HorizontalDivider(color = palette.lineWhisper)
                    TextButton(onClick = { scope.launch { page.savepoint() } }, modifier = Modifier.padding(8.dp)) {
                        Glyph(R.drawable.ic_bookmark, size = Theme.iconMd)
                        Spacer(Modifier.width(6.dp))
                        Text("Take a savepoint")
                    }
                }
            }
        }
    }
}

@Composable
private fun TimelineRow(revision: Revision, selected: Boolean, open: () -> Unit) {
    val refused = revision.origin == "rejected"
    Row(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(Theme.radiusSmall)).background(if (selected) palette.backgroundSelected else Color.Transparent)
            .clickable(onClick = open).padding(horizontal = 10.dp, vertical = 10.dp),
        verticalAlignment = Alignment.Top,
    ) {
        Box(Modifier.padding(top = 2.dp).size(10.dp).background(if (refused) palette.statusRejected else palette.accentBase, RoundedCornerShape(Theme.radiusPill)))
        Spacer(Modifier.width(12.dp))
        Column(Modifier.weight(1f)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(relative(revision.createdAt), style = Type.label, color = palette.contentPrimary, modifier = Modifier.weight(1f))
                Surface(color = if (refused) palette.statusBackgroundRejected else palette.backgroundTertiary, shape = RoundedCornerShape(Theme.radiusPill)) {
                    Text(
                        when (revision.origin) {
                            "rejected" -> "Refused"
                            "savepoint" -> "Savepoint"
                            "delete" -> "Deleted"
                            else -> "Earlier version"
                        },
                        style = Type.caption,
                        color = if (refused) palette.statusRejected else palette.contentSecondary,
                        modifier = Modifier.padding(horizontal = 8.dp, vertical = 2.dp),
                    )
                }
            }
            if (refused) Text("Refused: ${revision.reason()}", style = Type.footnote, color = palette.contentSecondary, modifier = Modifier.padding(top = 2.dp))
        }
    }
}

/** The page's comments, oldest first, and a field for a new one; a private space's sealed. */
@Composable
private fun Comments(workspace: Workspace, page: PageModel) {
    val scope = rememberCoroutineScope()
    var draft by remember { mutableStateOf("") }
    val comments = page.comments
    Column(Modifier.fillMaxSize()) {
        Box(Modifier.weight(1f)) {
            when {
                comments == null || comments.status == Pages.Status.LoadingFirstPage -> Waiting()
                comments.results.isEmpty() -> Empty(Icon.comment, "No comments yet", "Start a conversation about this page.")
                else -> LazyColumn(Modifier.fillMaxSize().padding(horizontal = Theme.spaceLg), verticalArrangement = Arrangement.spacedBy(Theme.spaceLg)) {
                    item { Spacer(Modifier.height(4.dp)) }
                    items(comments.results, key = { it.id }) { comment ->
                        Row {
                            Avatar(comment.name, 28.dp)
                            Spacer(Modifier.width(10.dp))
                            Column(Modifier.weight(1f)) {
                                Row(verticalAlignment = Alignment.CenterVertically) {
                                    Text(comment.name, style = Type.label, color = palette.contentPrimary)
                                    Spacer(Modifier.width(6.dp))
                                    Text(relative(comment.created), style = Type.caption, color = palette.contentTertiary)
                                }
                                Text(comment.text, style = Type.body, color = palette.contentPrimary)
                                Row(verticalAlignment = Alignment.CenterVertically) {
                                    TextButton(onClick = { scope.launch { page.react(comment.id) } }) {
                                        Text("👍 ${comment.reactions.toInt().takeIf { it > 0 } ?: ""}".trim(), style = Type.caption)
                                    }
                                    if (comment.author == workspace.user) {
                                        TextButton(onClick = { scope.launch { page.removeComment(comment.id) } }) { Text("Delete", style = Type.caption, color = palette.contentTertiary) }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        HorizontalDivider(color = palette.lineWhisper)
        Row(Modifier.fillMaxWidth().padding(8.dp).windowInsetsPadding(WindowInsets.ime), verticalAlignment = Alignment.CenterVertically) {
            OutlinedTextField(value = draft, onValueChange = { draft = it }, placeholder = { Text("Add a comment") }, modifier = Modifier.weight(1f), maxLines = 4)
            IconButton(onClick = {
                val text = draft
                draft = ""
                scope.launch { page.comment(text) }
            }, enabled = draft.isNotBlank()) { Glyph(R.drawable.ic_send, tint = palette.accentBase, description = "Send") }
        }
    }
}

/**
 * The formatting bar above the keyboard while a block has the cursor (§8.2 Editor, compact): the
 * marks of its selection, a link, indenting, an image, turning the block into another kind.
 */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun FormatBar(body: Body, block: Body.Block, images: Images, modifier: Modifier) {
    val focus = LocalFocusManager.current
    val selection = block.field.selection
    var linking by remember { mutableStateOf(false) }
    HorizontalFloatingToolbar(
        expanded = true,
        colors = FloatingToolbarDefaults.standardFloatingToolbarColors(toolbarContainerColor = palette.backgroundSecondary),
        modifier = modifier,
    ) {
        Row(Modifier.horizontalScroll(rememberScrollState()), verticalAlignment = Alignment.CenterVertically) {
            for ((key, icon, label) in MARKS) {
                IconToggleButton(
                    checked = !selection.collapsed && body.marked(block, key, selection),
                    onCheckedChange = { body.mark(block, key, true) },
                    enabled = !selection.collapsed,
                ) { Glyph(icon, description = label) }
            }
            IconButton(onClick = { linking = true }, enabled = !selection.collapsed) { Glyph(Icon.link, description = "Link") }
            VerticalDivider(Modifier.height(24.dp).padding(horizontal = 4.dp), color = palette.lineStandard)
            IconButton(onClick = { body.outdentLater(block.id) }) { Glyph(R.drawable.ic_format_indent_decrease, description = "Outdent") }
            IconButton(onClick = { body.indent(block.id) }) { Glyph(R.drawable.ic_format_indent_increase, description = "Indent") }
            if (images.enabled) {
                IconButton(onClick = images.pick) { Glyph(Icon.image, description = "Add image") }
                IconButton(onClick = images.shoot) { Glyph(R.drawable.ic_photo_camera, description = "Take photo") }
            }
            IconButton(onClick = { body.slash = Body.Slash(block.id, selection.end, "") }) { Glyph(Icon.text, description = "Turn into") }
            IconButton(onClick = { focus.clearFocus() }) { Glyph(R.drawable.ic_keyboard_hide, description = "Done") }
        }
    }
    if (linking) {
        var address by remember { mutableStateOf("https://") }
        AlertDialog(
            onDismissRequest = { linking = false },
            title = { Text("Link", style = Type.title) },
            text = {
                OutlinedTextField(
                    value = address,
                    onValueChange = { address = it },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, imeAction = ImeAction.Done),
                )
            },
            confirmButton = {
                TextButton(onClick = {
                    linking = false
                    body.mark(block, "link", address.trim().ifEmpty { null })
                }) { Text("Apply") }
            },
            dismissButton = { TextButton(onClick = { linking = false }) { Text("Cancel") } },
        )
    }
}

/** The bar while blocks are selected: turn them into another kind, copy, cut, paste after them, delete. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun SelectionBar(body: Body, modifier: Modifier) {
    val clipboard = LocalClipboardManager.current
    var turning by remember { mutableStateOf(false) }
    Box(modifier) {
        DropdownMenu(expanded = turning, onDismissRequest = { turning = false }, shape = RoundedCornerShape(Theme.radiusSmall)) {
            for (kind in KINDS.filter { it.type != "divider" }) {
                DropdownMenuItem(
                    text = { Text(kind.label) },
                    leadingIcon = { Glyph(kind.icon, size = Theme.iconMd) },
                    onClick = {
                        turning = false
                        body.turn(kind.type, kind.props)
                    },
                )
            }
        }
        HorizontalFloatingToolbar(expanded = true, colors = FloatingToolbarDefaults.standardFloatingToolbarColors(toolbarContainerColor = palette.backgroundSecondary)) {
            IconButton(onClick = { turning = true }) { Glyph(Icon.text, description = "Turn into") }
            IconButton(onClick = { clipboard.setText(AnnotatedString(body.copy())) }) { Glyph(Icon.copy, description = "Copy") }
            IconButton(onClick = {
                clipboard.setText(AnnotatedString(body.copy()))
                body.remove()
            }) { Glyph(R.drawable.ic_content_cut, description = "Cut") }
            IconButton(onClick = {
                val after = body.entries.lastOrNull { it.id in body.selected }?.id
                body.selected.clear()
                body.paste(after, clipboard.getText()?.text)
            }) { Glyph(R.drawable.ic_content_paste, description = "Paste after") }
            IconButton(onClick = body::remove) { Glyph(Icon.trash, description = "Delete blocks") }
            IconButton(onClick = { body.selected.clear() }) { Glyph(Icon.close, description = "Done") }
        }
    }
}

/** What the bars ask for an image with: the Photo Picker, or the camera. */
private class Images(val pick: () -> Unit, val shoot: () -> Unit, val enabled: Boolean)

/** A picked image: its bytes as stored, and the picture shown at once, upright and at most 1440 wide. */
private class Picked(val bytes: ByteArray, val preview: ImageBitmap, val name: String, val type: String)

private suspend fun picked(context: Context, uri: Uri): Picked? =
    withContext(Dispatchers.IO) {
        runCatching {
            val resolver = context.contentResolver
            val bytes = resolver.openInputStream(uri)?.use { it.readBytes() } ?: return@runCatching null
            val name = resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { cursor ->
                if (cursor.moveToFirst()) cursor.getString(0) else null
            } ?: "Image.jpg"
            val preview = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
                ImageDecoder.decodeBitmap(ImageDecoder.createSource(ByteBuffer.wrap(bytes))) { decoder, info, _ ->
                    val width = info.size.width
                    if (width > 1440) decoder.setTargetSize(1440, info.size.height * 1440 / width)
                    decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
                }
            } else {
                BitmapFactory.decodeByteArray(bytes, 0, bytes.size)
            } ?: return@runCatching null
            Picked(bytes, preview.asImageBitmap(), name, resolver.getType(uri) ?: "image/jpeg")
        }.getOrNull()
    }

/** Where the camera writes its photo: one file in the app's cache, shared with the camera through the app's provider. */
private fun camera(context: Context): Uri {
    val file = File(context.cacheDir, "camera").apply { mkdirs() }.resolve("photo.jpg")
    return FileProvider.getUriForFile(context, "${context.packageName}.files", file)
}

/**
 * A lifted block's drag: the entry it was lifted from, its height, and the entry it would follow
 * if dropped now (-1 when it would go first). The entries between part by its height to show where.
 */
private data class Lift(val from: Int, val size: Int, val above: Int)

private val STAMP = SimpleDateFormat("MMM d, h.mm.ss a", Locale.getDefault())

private val TIME = SimpleDateFormat("MMM d, h:mm a", Locale.getDefault())

private val MARKS = listOf(
    Triple("bold", R.drawable.ic_format_bold, "Bold"),
    Triple("italic", R.drawable.ic_format_italic, "Italic"),
    Triple("underline", R.drawable.ic_format_underlined, "Underline"),
    Triple("strike", R.drawable.ic_format_strikethrough, "Strikethrough"),
    Triple("code", R.drawable.ic_code, "Code"),
)

private val EMOJI = listOf("📄", "📝", "📌", "📚", "🗂️", "🧭", "🚀", "💡", "✅", "🎯", "🛠️", "🔒", "🌱", "🍳", "✈️", "🎨", "📈", "🧪")

private val WASHES: List<(Palette) -> Color> = listOf({ it.washBlue }, { it.washGreen }, { it.washPurple }, { it.washOrange }, { it.washPink }, { it.washYellow })
