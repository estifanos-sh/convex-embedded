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
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalContext
import androidx.core.content.FileProvider
import java.io.File
import java.nio.ByteBuffer
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.Crossfade
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.background
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.graphics.Color
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.IconToggleButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.VerticalDivider
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.zIndex
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.AssistChip
import androidx.compose.material3.AssistChipDefaults
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CenterAlignedTopAppBar
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.FloatingToolbarDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.HorizontalFloatingToolbar
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.InputChip
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.LoadingIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SegmentedListItem
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.structuralEqualityPolicy
import androidx.compose.runtime.derivedStateOf
import androidx.compose.animation.core.animateIntAsState
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.unit.dp
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.doubleOrNull

/**
 * One document: its title and body edited in place, its likes, tags and review status, and its
 * revisions; loading until the device holds the row and every block of the body. [inPane] is the
 * note beside the list, which leaves going back to the list beside it.
 */
@OptIn(ExperimentalMaterial3Api::class, ExperimentalMaterial3ExpressiveApi::class)
@Composable
fun NoteScreen(note: NoteModel, app: AppModel, inPane: Boolean) {
    val scope = rememberCoroutineScope()
    val haptics = LocalHapticFeedback.current
    var deleting by remember { mutableStateOf(false) }
    val context = LocalContext.current
    val pick = rememberLauncherForActivityResult(ActivityResultContracts.PickVisualMedia()) { uri ->
        if (uri != null) scope.launch { picked(context, uri)?.let { note.body.image(it.bytes, it.preview, it.name, it.type) } }
    }
    val photo = remember { camera(context) }
    val shoot = rememberLauncherForActivityResult(ActivityResultContracts.TakePicture()) { taken ->
        if (taken) scope.launch { picked(context, photo)?.let { note.body.image(it.bytes, it.preview, "Photo ${STAMP.format(Date())}.jpg", it.type) } }
    }
    val images = Images(
        pick = { pick.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly)) },
        shoot = { shoot.launch(photo) },
    )
    val colors = MaterialTheme.colorScheme
    val container = if (inPane) colors.surfaceContainerLow else colors.surface
    Scaffold(
        containerColor = container,
        modifier = if (inPane) Modifier.padding(end = 16.dp, bottom = 16.dp).clip(MaterialTheme.shapes.extraLarge) else Modifier,
        topBar = {
            CenterAlignedTopAppBar(
                navigationIcon = {
                    if (!inPane) {
                        IconButton(onClick = app::back) {
                            Icon(painterResource(R.drawable.ic_arrow_back), contentDescription = "Back")
                        }
                    }
                },
                title = {
                    StatusPill(app.connection.link, app.connection.pending, app.connection.outdated, note.saving, note.saveFailure) {
                        note.title.retry()
                        note.body.retry()
                    }
                },
                colors = TopAppBarDefaults.topAppBarColors(containerColor = container),
            )
        },
    ) { padding ->
        val state = when {
            note.unavailable != null -> 0
            note.loaded -> 1
            else -> 2
        }
        // The editor and its toolbar keep clear of the keyboard and the navigation bar themselves.
        val bottom = WindowInsets.ime.union(WindowInsets.navigationBars)
        Box(Modifier.padding(top = padding.calculateTopPadding()).fillMaxSize()) {
            Crossfade(state, label = "note") { shown ->
                when (shown) {
                    0 -> Placeholder("Document unavailable", note.unavailable.orEmpty(), error = true, action = "Open again" to note::reopen)
                    1 -> Editor(note, app)
                    else -> Loading("Opening")
                }
            }
            val bar = Modifier.align(Alignment.BottomCenter).windowInsetsPadding(bottom).padding(bottom = 16.dp)
            val focused = note.body.focused?.let(note.body::block)
            when {
                note.body.selected.isNotEmpty() -> SelectionBar(note.body, bar)
                focused != null -> FormatBar(note.body, focused, images, bar)
                else -> NoteBar(note, images, bar, deleting = { deleting = true })
            }
        }
    }
    if (deleting) {
        val title = note.title.draft.ifEmpty { "Untitled" }
        AlertDialog(
            onDismissRequest = { deleting = false },
            icon = { Icon(painterResource(R.drawable.ic_delete), contentDescription = null) },
            title = { Text("Delete this document?") },
            text = { Text("“$title” will be removed from every device.") },
            confirmButton = {
                TextButton(onClick = {
                    deleting = false
                    haptics.performHapticFeedback(HapticFeedbackType.Reject)
                    scope.launch { app.delete(note.id) }
                }) { Text("Delete Document", color = colors.error) }
            },
            dismissButton = { TextButton(onClick = { deleting = false }) { Text("Cancel") } },
        )
    }
    if (note.revisionsShown) RevisionsSheet(note)
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun NoteBar(note: NoteModel, images: Images, modifier: Modifier, deleting: () -> Unit) {
    val scope = rememberCoroutineScope()
    val haptics = LocalHapticFeedback.current
    val colors = MaterialTheme.colorScheme
    HorizontalFloatingToolbar(
        expanded = true,
        colors = FloatingToolbarDefaults.vibrantFloatingToolbarColors(),
        modifier = modifier,
    ) {
        val meta = note.meta.value
        TextButton(
            onClick = {
                haptics.performHapticFeedback(HapticFeedbackType.Confirm)
                scope.launch { note.like() }
            },
            enabled = meta != null,
            colors = ButtonDefaults.textButtonColors(contentColor = colors.onPrimaryContainer),
            modifier = Modifier.semantics { contentDescription = "Like document" },
        ) {
            Icon(painterResource(R.drawable.ic_favorite_fill1), contentDescription = null, modifier = Modifier.size(20.dp))
            Spacer(Modifier.size(6.dp))
            Text(meta?.let { "${it.likes.toInt()}" } ?: "–")
        }
        IconButton(onClick = images.pick, enabled = note.whole) {
            Icon(painterResource(R.drawable.ic_add_photo_alternate), contentDescription = "Add image")
        }
        IconButton(onClick = images.shoot, enabled = note.whole) {
            Icon(painterResource(R.drawable.ic_photo_camera), contentDescription = "Take photo")
        }
        IconButton(onClick = { note.revisionsShown = true }, enabled = note.loaded) {
            Icon(painterResource(R.drawable.ic_history), contentDescription = "Revisions")
        }
        IconButton(onClick = deleting, enabled = note.read.value?.isNotEmpty() == true) {
            Icon(painterResource(R.drawable.ic_delete), contentDescription = "Delete Document")
        }
    }
}

/**
 * The formatting bar over the keyboard while a block has the cursor: the marks of its selection,
 * a link, indenting, and turning the block into another kind.
 */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun FormatBar(body: Body, block: Body.Block, images: Images, modifier: Modifier) {
    val focus = LocalFocusManager.current
    val selection = block.field.selection
    var linking by remember { mutableStateOf(false) }
    HorizontalFloatingToolbar(
        expanded = true,
        colors = FloatingToolbarDefaults.standardFloatingToolbarColors(),
        modifier = modifier,
    ) {
        Row(Modifier.horizontalScroll(rememberScrollState()), verticalAlignment = Alignment.CenterVertically) {
            for ((key, icon, label) in MARKS) {
                IconToggleButton(
                    checked = !selection.collapsed && body.marked(block, key, selection),
                    onCheckedChange = { body.mark(block, key, true) },
                    enabled = !selection.collapsed,
                ) { Icon(painterResource(icon), contentDescription = label) }
            }
            IconButton(onClick = { linking = true }, enabled = !selection.collapsed) {
                Icon(painterResource(R.drawable.ic_link), contentDescription = "Link")
            }
            VerticalDivider(Modifier.height(24.dp).padding(horizontal = 4.dp))
            IconButton(onClick = { body.outdentLater(block.id) }) {
                Icon(painterResource(R.drawable.ic_format_indent_decrease), contentDescription = "Outdent")
            }
            IconButton(onClick = { body.indent(block.id) }) {
                Icon(painterResource(R.drawable.ic_format_indent_increase), contentDescription = "Indent")
            }
            IconButton(onClick = images.pick) {
                Icon(painterResource(R.drawable.ic_add_photo_alternate), contentDescription = "Add image")
            }
            IconButton(onClick = { body.slash = Body.Slash(block.id, selection.end, "") }) {
                Icon(painterResource(R.drawable.ic_text_fields), contentDescription = "Turn into")
            }
            IconButton(onClick = { focus.clearFocus() }) {
                Icon(painterResource(R.drawable.ic_keyboard_hide), contentDescription = "Done")
            }
        }
    }
    if (linking) {
        var address by remember { mutableStateOf("https://") }
        AlertDialog(
            onDismissRequest = { linking = false },
            icon = { Icon(painterResource(R.drawable.ic_link), contentDescription = null) },
            title = { Text("Link") },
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
        DropdownMenu(expanded = turning, onDismissRequest = { turning = false }, shape = MaterialTheme.shapes.large) {
            for (kind in KINDS.filter { it.type != "divider" }) {
                DropdownMenuItem(
                    text = { Text(kind.label) },
                    leadingIcon = { Icon(painterResource(kind.icon), contentDescription = null) },
                    onClick = {
                        turning = false
                        body.turn(kind.type, kind.props)
                    },
                )
            }
        }
        HorizontalFloatingToolbar(
            expanded = true,
            colors = FloatingToolbarDefaults.vibrantFloatingToolbarColors(),
        ) {
            IconButton(onClick = { turning = true }) { Icon(painterResource(R.drawable.ic_text_fields), contentDescription = "Turn into") }
            IconButton(onClick = { clipboard.setText(AnnotatedString(body.copy())) }) {
                Icon(painterResource(R.drawable.ic_content_copy), contentDescription = "Copy")
            }
            IconButton(onClick = {
                clipboard.setText(AnnotatedString(body.copy()))
                body.remove()
            }) { Icon(painterResource(R.drawable.ic_content_cut), contentDescription = "Cut") }
            IconButton(onClick = {
                val after = body.entries.lastOrNull { it.id in body.selected }?.id
                body.selected.clear()
                body.paste(after, clipboard.getText()?.text)
            }) { Icon(painterResource(R.drawable.ic_content_paste), contentDescription = "Paste after") }
            IconButton(onClick = body::remove) { Icon(painterResource(R.drawable.ic_delete), contentDescription = "Delete blocks") }
            IconButton(onClick = { body.selected.clear() }) { Icon(painterResource(R.drawable.ic_close), contentDescription = "Done") }
        }
    }
}

/** What the bars ask for an image with: the Photo Picker, or the camera. */
private class Images(val pick: () -> Unit, val shoot: () -> Unit)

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

private val STAMP = SimpleDateFormat("MMM d, h.mm.ss a", Locale.getDefault())

private val MARKS = listOf(
    Triple("bold", R.drawable.ic_format_bold, "Bold"),
    Triple("italic", R.drawable.ic_format_italic, "Italic"),
    Triple("underline", R.drawable.ic_format_underlined, "Underline"),
    Triple("strike", R.drawable.ic_format_strikethrough, "Strikethrough"),
    Triple("code", R.drawable.ic_code, "Code"),
)

/** A field's text and selection, following [text] when it changes under the field. */
@Composable
private fun follow(text: String): Pair<TextFieldValue, (TextFieldValue) -> TextFieldValue> {
    var field by remember { mutableStateOf(TextFieldValue(text, TextRange(text.length))) }
    if (field.text != text) {
        val end = minOf(field.selection.end, text.length)
        field = TextFieldValue(text, TextRange(minOf(field.selection.start, end), end))
    }
    return field to { next -> next.also { field = it } }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun Editor(note: NoteModel, app: AppModel) {
    val body = note.body
    val colors = MaterialTheme.colorScheme
    val typography = MaterialTheme.typography
    val dark = colors.surface.luminance() < 0.5f
    val link = colors.primary
    val code = colors.onSurface.copy(alpha = 0.08f)
    LaunchedEffect(dark, link, code) { body.styles = Styles(dark, link, code) }
    val list = rememberLazyListState()
    val lifted = RoundedCornerShape(12.dp)
    val dragged = remember { mutableFloatStateOf(0f) }
    val head = 4
    val pending = body.uploads.groupBy { it.after }
    val start = head + (pending[null]?.size ?: 0)
    val lift by remember(body, list, start) {
        derivedStateOf(structuralEqualityPolicy()) {
            val id = body.dragging ?: return@derivedStateOf null
            val from = body.entries.indexOfFirst { it.id == id }
            val items = list.layoutInfo.visibleItemsInfo
            val held = items.firstOrNull { it.index == start + from } ?: return@derivedStateOf null
            val center = held.offset + held.size / 2 + dragged.floatValue
            val shown = items.filter { it.index >= start && it.index < start + body.entries.size && it.index != held.index }
            val above = shown.lastOrNull { it.offset + it.size / 2 < center }?.index
                ?: (minOf(held.index, shown.firstOrNull()?.index ?: held.index) - 1)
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
    LazyColumn(
        state = list,
        modifier = Modifier.fillMaxSize().windowInsetsPadding(WindowInsets.ime.union(WindowInsets.navigationBars)),
    ) {
        item(key = "title", contentType = "title") {
            val (title, titled) = follow(note.title.draft)
            val heading = typography.headlineMediumEmphasized.copy(color = colors.onSurface)
            BasicTextField(
                value = title,
                onValueChange = { note.type(titled(it).text) },
                textStyle = heading,
                cursorBrush = SolidColor(colors.primary),
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Next),
                keyboardActions = KeyboardActions(onNext = {
                    body.entries.firstOrNull()?.let { body.focus = Body.Focus(it.id, TextRange(0)) } ?: body.append()
                }),
                decorationBox = { inner ->
                    Box {
                        if (title.text.isEmpty()) Text("Untitled", style = heading, color = colors.onSurfaceVariant)
                        inner()
                    }
                },
                modifier = Modifier.fillMaxWidth().padding(horizontal = 24.dp).padding(top = 8.dp)
                    .semantics { contentDescription = "Document title" },
            )
        }
        item(key = "meta", contentType = "meta") { MetaBar(note, Modifier.padding(horizontal = 24.dp, vertical = 8.dp)) }
        item(key = "failure", contentType = "failure") {
            (note.saveFailure ?: note.failure)?.let { failure ->
                Banner(failure, Modifier.padding(horizontal = 16.dp).padding(bottom = 8.dp)) { note.failure = null }
            }
        }
        item(key = "rule", contentType = "rule") {
            HorizontalDivider(Modifier.padding(horizontal = 24.dp).padding(bottom = 8.dp), color = colors.outlineVariant)
        }
        pending[null]?.let { uploads -> items(uploads, key = { it.token }) { UploadItem(it, 0) } }
        itemsIndexed(body.entries, key = { _, entry -> body.key(entry.id) }, contentType = { _, entry -> body.block(entry.id)?.row?.let { row -> if (row.line) "text" else row.type } ?: "text" }) { index, entry ->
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
                    .zIndex(if (moving) 1f else 0f)
                    .graphicsLayer {
                        translationY = if (moving) dragged.floatValue else parted.toFloat()
                        shadowElevation = if (moving) 8.dp.toPx() else 0f
                        shape = lifted
                    }
                    .background(if (moving) colors.surfaceContainerLow else Color.Transparent, lifted)
                    .then(if (moving) Modifier else Modifier.animateItem()),
            )
            pending[entry.id]?.forEach { UploadItem(it, entry.depth) }
        }
        item(key = "end", contentType = "end") {
            BodyEnd(body)
            Column(Modifier.padding(start = 24.dp, end = 24.dp, bottom = 96.dp)) {
                PerfReadout(app.perf, listOf(Perf.Kind.Open, Perf.Kind.Keystroke))
            }
        }
    }
}

/**
 * Tags and review status; likes are on the toolbar. Likes and tags are collaborative values
 * written as plain ones, so every device's likes add up and tags merge.
 */
@Composable
private fun MetaBar(note: NoteModel, modifier: Modifier) {
    val scope = rememberCoroutineScope()
    val focus = LocalFocusManager.current
    val colors = MaterialTheme.colorScheme
    var tag by remember { mutableStateOf("") }
    val meta = note.meta.value
    Row(
        modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        AnimatedVisibility(note.review.value != null) {
            val review = note.review.value
            AssistChip(
                onClick = {},
                label = { Text(review?.status.orEmpty().replaceFirstChar { it.uppercase() }) },
                leadingIcon = { Icon(painterResource(R.drawable.ic_verified), contentDescription = null, Modifier.size(AssistChipDefaults.IconSize)) },
                modifier = Modifier.semantics { contentDescription = "Review status ${review?.status}" },
            )
        }
        meta?.tags.orEmpty().sorted().forEach { held ->
            InputChip(
                selected = false,
                onClick = { scope.launch { note.tag(held, present = false) } },
                label = { Text("#$held") },
                trailingIcon = { Icon(painterResource(R.drawable.ic_close), contentDescription = "Remove tag $held", Modifier.size(16.dp)) },
            )
        }
        BasicTextField(
            value = tag,
            onValueChange = { tag = it },
            enabled = meta != null,
            singleLine = true,
            textStyle = MaterialTheme.typography.labelLarge.copy(color = colors.onSurface),
            cursorBrush = SolidColor(colors.primary),
            keyboardOptions = KeyboardOptions(
                capitalization = KeyboardCapitalization.None,
                autoCorrectEnabled = false,
                imeAction = ImeAction.Done,
            ),
            keyboardActions = KeyboardActions(onDone = {
                val held = tag.trim()
                tag = ""
                focus.clearFocus()
                if (held.isNotEmpty()) scope.launch { note.tag(held, present = true) }
            }),
            decorationBox = { inner ->
                Box {
                    if (tag.isEmpty()) Text("Add tag", style = MaterialTheme.typography.labelLarge, color = colors.onSurfaceVariant)
                    inner()
                }
            },
            modifier = Modifier.width(90.dp),
        )
    }
}

/**
 * A document's revisions: the writes the deployment refused, kept rather than lost, and the
 * savepoints taken; restoring one writes it back as an ordinary replicated mutation.
 */
@OptIn(ExperimentalMaterial3Api::class, ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun RevisionsSheet(note: NoteModel) {
    val scope = rememberCoroutineScope()
    val sheet = rememberModalBottomSheetState()
    var busy by remember { mutableStateOf(false) }
    var selected by remember { mutableStateOf<NoteModel.Revision?>(null) }
    LaunchedEffect(Unit) { note.openRevisions() }
    val dismiss = {
        note.revisionsShown = false
        note.closeRevisions()
    }
    ModalBottomSheet(onDismissRequest = dismiss, sheetState = sheet) {
        val open = selected
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (open == null) {
                TextButton(onClick = dismiss) { Text("Done") }
            } else {
                IconButton(onClick = { selected = null }) {
                    Icon(painterResource(R.drawable.ic_arrow_back), contentDescription = "Back")
                }
            }
            Text(
                open?.let { origin(it.origin) } ?: "Revisions",
                style = MaterialTheme.typography.titleMedium,
                modifier = Modifier.weight(1f),
            )
            if (open == null) {
                IconButton(enabled = !busy, onClick = {
                    scope.launch {
                        busy = true
                        note.savepoint()
                        busy = false
                    }
                }) { Icon(painterResource(R.drawable.ic_save), contentDescription = "Savepoint") }
            } else {
                IconButton(enabled = !busy, onClick = {
                    scope.launch {
                        busy = true
                        note.restore(open.revId)
                        busy = false
                        if (note.failure == null) selected = null
                    }
                }) { Icon(painterResource(R.drawable.ic_undo), contentDescription = "Restore") }
            }
        }
        Box(Modifier.fillMaxWidth().height(480.dp)) {
            if (open != null) {
                RevisionDetail(note, open)
            } else {
                when (val state = note.revisions?.state ?: Live.State.Loading) {
                    Live.State.Loading -> Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) { LoadingIndicator() }
                    is Live.State.Failed -> Placeholder("Couldn’t read revisions", state.message, error = true)
                    is Live.State.Ready -> RevisionList(
                        state.value.page.filter { it.status == "retained" }.sortedByDescending { it.createdAt },
                    ) { selected = it }
                }
            }
        }
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun RevisionList(revisions: List<NoteModel.Revision>, open: (NoteModel.Revision) -> Unit) {
    if (revisions.isEmpty()) {
        Placeholder(
            "No revisions yet",
            "A write the app refused is kept here instead of being lost. Take a savepoint to come back to.",
        )
        return
    }
    LazyColumn(Modifier.fillMaxSize().padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(ListItemDefaults.SegmentedGap)) {
        for ((kind, title) in SECTIONS) {
            val entries = revisions.filter { section(it.origin) == kind }
            if (entries.isEmpty()) continue
            item(key = kind) {
                Text(
                    title,
                    style = MaterialTheme.typography.labelLarge,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(start = 8.dp, top = 16.dp, bottom = 6.dp),
                )
            }
            itemsIndexed(entries, key = { _, revision -> revision.revId }) { index, revision ->
                SegmentedListItem(
                    onClick = { open(revision) },
                    shapes = ListItemDefaults.segmentedShapes(index, entries.size),
                    leadingContent = {
                        Icon(
                            painterResource(if (revision.origin == "rejected") R.drawable.ic_block else R.drawable.ic_bookmark_fill1),
                            contentDescription = null,
                        )
                    },
                    supportingContent = { Text(TIME.format(Date(revision.createdAt.toLong()))) },
                ) { Text(origin(revision.origin)) }
            }
        }
    }
}

@Composable
private fun RevisionDetail(note: NoteModel, revision: NoteModel.Revision) {
    Column(Modifier.fillMaxSize().padding(horizontal = 24.dp)) {
        Text(
            if (revision.deleted) "A deletion" else "What this revision holds",
            style = MaterialTheme.typography.labelLarge,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(vertical = 8.dp),
        )
        val fields = revision.value as? JsonObject
        for (field in listOf("title", "status", "reviewer", "updatedAt")) {
            val value = fields?.get(field) ?: continue
            Labeled(field, shown(field, value))
        }
        revision.code?.let { Labeled("refused", it) }
        revision.data?.let { Labeled("why", it.shown) }
        note.failure?.let { Banner(it, Modifier.padding(top = 12.dp)) { note.failure = null } }
    }
}

@Composable
private fun Labeled(label: String, value: String) {
    Row(Modifier.fillMaxWidth().padding(vertical = 6.dp)) {
        Text(label, style = MaterialTheme.typography.bodyLarge, modifier = Modifier.weight(1f))
        Text(value, style = MaterialTheme.typography.bodyLarge, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

private fun shown(field: String, value: kotlinx.serialization.json.JsonElement): String {
    val ms = (value as? JsonPrimitive)?.takeIf { field == "updatedAt" }?.doubleOrNull
    return ms?.let { TIME.format(Date(it.toLong())) } ?: value.shown
}

private val SECTIONS = listOf("rejected" to "Rejected writes", "savepoint" to "Savepoints", "other" to "Earlier versions")

private fun section(origin: String): String = if (origin == "rejected" || origin == "savepoint") origin else "other"

private fun origin(origin: String): String =
    when (origin) {
        "delete" -> "Deleted row"
        "displaced" -> "Displaced version"
        "rejected" -> "Rejected write"
        else -> "Savepoint"
    }

private val TIME = SimpleDateFormat("MMM d, h:mm:ss a", Locale.getDefault())

/**
 * A lifted block's drag: the entry it was lifted from, its height, and the entry it would follow
 * if dropped now (-1 when it would go first). The entries between part by its height to show where.
 */
private data class Lift(val from: Int, val size: Int, val above: Int)
