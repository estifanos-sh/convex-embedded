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
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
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
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.imePadding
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
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.OutputTransformation
import androidx.compose.foundation.text.input.TextFieldDecorator
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.AssistChip
import androidx.compose.material3.FilterChip
import androidx.compose.material3.BottomAppBar
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FloatingActionButton
import androidx.compose.material3.FloatingActionButtonDefaults
import androidx.compose.material3.IconButton
import androidx.compose.material3.IconToggleButton
import androidx.compose.material3.InputChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TextField
import androidx.compose.material3.SheetValue
import androidx.compose.material3.rememberBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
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
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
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
 * One page: the top bar with Share, History and the menu; the column of title and blocks; and,
 * for an editor, Material's bottom app bar for a checklist, text style and a photo, with the pen.
 * Loading until the row and every block are here; a sealed page this device cannot open says so.
 */
@Composable
fun PageScreen(workspace: Workspace, page: PageModel) {
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    val pick = rememberLauncherForActivityResult(ActivityResultContracts.PickVisualMedia()) { uri ->
        if (uri != null) scope.launch { picked(context, uri)?.let { page.body.image(it.bytes, it.preview, it.name, it.type) } }
    }
    val photo = remember { camera(context) }
    val shoot = rememberLauncherForActivityResult(ActivityResultContracts.TakePicture()) { taken ->
        if (taken) scope.launch { picked(context, photo)?.let { page.body.image(it.bytes, it.preview, "Photo ${STAMP.format(Date())}.jpg", it.type) } }
    }
    // Remembered, so the bottom bar, which takes it, skips while the page recomposes around it.
    val images = remember(pick, shoot, photo, page.private) {
        Images(
            pick = { pick.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly)) },
            shoot = { shoot.launch(photo) },
            // A private space's image is sealed through an upload URL, which needs the deployment;
            // this demo stores images in shared spaces only.
            enabled = !page.private,
        )
    }
    val editor = workspace.entry(page.space)?.member?.role != "viewer" && !page.locked
    val writing = editor && page.loaded
    Column(Modifier.fillMaxSize()) {
        PageBar(workspace, page)
        Box(Modifier.weight(1f).fillMaxWidth()) {
            when {
                page.forged -> Centered { SealedRow(locked = false, forged = true) }
                page.sealed -> Centered { SealedRow(locked = workspace.locked) }
                page.unavailable != null -> page.unavailable?.let { Empty("This page didn’t open", it, action = "Try again" to page::reopen) }
                page.loaded -> Editor(page, insets = !writing) { Together(workspace, page.space) }
                else -> Waiting()
            }
        }
        if (writing) PageBottomBar(page.body, images)
    }
    if (page.commenting) CommentsSheet(workspace, page)
    if (page.sharing) ShareDialog(workspace, page.space) { page.sharing = false }
}

@Composable
private fun Centered(content: @Composable () -> Unit) {
    Box(Modifier.fillMaxSize().padding(horizontal = 24.dp, vertical = 16.dp), contentAlignment = Alignment.TopStart) {
        Box(Modifier.widthIn(max = Theme.layoutColumn)) { content() }
    }
}

/** The one dialog the page's menu opens at a time. */
private enum class PageDialog { Icon, Tag, Trash }

/** The page's top bar: back; Share, History and the menu, where favorites, comments, the lock and Trash are. */
@Composable
private fun PageBar(workspace: Workspace, page: PageModel) {
    val scope = rememberCoroutineScope()
    var menu by remember { mutableStateOf(false) }
    var dialog by remember { mutableStateOf<PageDialog?>(null) }
    val entry = workspace.entry(page.space)
    val pinned = page.id in workspace.pinned
    val editor = entry?.member?.role != "viewer"
    Bar(navigation = { Back(workspace) }) {
        IconButton(onClick = { page.sharing = true }) { Glyph(Icon.shared, description = "Members") }
        IconButton(onClick = { workspace.go(Route.History(page.id, page.space)) }) { Glyph(Icon.history, description = "History") }
        Box {
            IconButton(onClick = { menu = true }) { Glyph(Icon.more, description = "More") }
            DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                val item = { label: String, run: () -> Unit ->
                    @Composable {
                        DropdownMenuItem(text = { Text(label) }, onClick = {
                            menu = false
                            run()
                        })
                    }
                }
                item(if (pinned) "Remove from favorites" else "Add to favorites") { scope.launch { workspace.pin(page.id) } }()
                item("Comments") { page.openComments() }()
                item("Take a savepoint") {
                    scope.launch {
                        page.savepoint()
                        workspace.notice = Notice("Savepoint taken")
                    }
                }()
                if (editor) {
                    item(if (page.icon.isNullOrEmpty()) "Add an icon" else "Change the icon") { dialog = PageDialog.Icon }()
                    item("Add a tag") { dialog = PageDialog.Tag }()
                    item(if (page.locked) "Unlock page" else "Lock page") { scope.launch { page.lock(!page.locked) } }()
                    item("Move to Trash") { dialog = PageDialog.Trash }()
                }
            }
        }
    }
    if (dialog == PageDialog.Trash) {
        AlertDialog(
            onDismissRequest = { dialog = null },
            title = { Text("Move this page to Trash?") },
            text = { Text("${page.title.draft.ifEmpty { "Untitled" }} and its subpages move to Trash. You can restore them for 30 days.") },
            confirmButton = {
                TextButton(onClick = {
                    dialog = null
                    scope.launch { workspace.trashPage(page.id) }
                }) { Text("Move to Trash") }
            },
            dismissButton = { TextButton(onClick = { dialog = null }) { Text("Cancel") } },
        )
    }
    if (dialog == PageDialog.Tag) {
        var tag by remember { mutableStateOf("") }
        AlertDialog(
            onDismissRequest = { dialog = null },
            title = { Text("Add a tag") },
            text = { TextField(value = tag, onValueChange = { tag = it }, label = { Text("Tag") }, singleLine = true, modifier = Modifier.fillMaxWidth()) },
            confirmButton = {
                TextButton(onClick = {
                    dialog = null
                    scope.launch { page.tag(tag.trim(), true) }
                }, enabled = tag.isNotBlank()) { Text("Add") }
            },
            dismissButton = { TextButton(onClick = { dialog = null }) { Text("Cancel") } },
        )
    }
    if (dialog == PageDialog.Icon) IconSheet(page) { dialog = null }
}

/** The page's icon: one of a short set of emoji, or none, in a modal bottom sheet. */
@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
private fun IconSheet(page: PageModel, close: () -> Unit) {
    val scope = rememberCoroutineScope()
    val icon = page.icon
    ModalBottomSheet(onDismissRequest = close, sheetState = rememberBottomSheetState(SheetValue.Hidden, setOf(SheetValue.Hidden, SheetValue.Expanded))) {
        Column(Modifier.padding(horizontal = 24.dp).padding(bottom = 24.dp)) {
            Text("Icon", style = MaterialTheme.typography.titleLarge)
            Spacer(Modifier.height(16.dp))
            FlowRow(horizontalArrangement = Arrangement.spacedBy(4.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                for (emoji in EMOJI) {
                    IconButton(onClick = {
                        close()
                        scope.launch { page.icon(emoji) }
                    }, modifier = Modifier.size(48.dp)) { Text(emoji, style = MaterialTheme.typography.headlineSmall) }
                }
            }
            if (!icon.isNullOrEmpty()) {
                TextButton(onClick = {
                    close()
                    scope.launch { page.icon(null) }
                }, modifier = Modifier.padding(top = 8.dp)) { Text("Remove the icon") }
            }
        }
    }
}

/**
 * The page's column: its icon when it has one, the title, the one line of when it was edited and
 * its tags, then each block in its own field. A block lifts on a long press to move it. [insets]
 * holds the column above the keyboard when no bottom bar does.
 */
@Composable
private fun Editor(page: PageModel, insets: Boolean, together: @Composable () -> Unit) {
    val body = page.body
    val shown = palette
    LaunchedEffect(shown) { body.styles = Styles(shown) }
    val list = rememberLazyListState()
    val lifted = RoundedCornerShape(Theme.radiusMedium)
    val dragged = remember { mutableFloatStateOf(0f) }
    val head = 4
    val pending = body.uploads.groupBy { it.after }
    val start = head + (pending[null]?.size ?: 0)
    val margin = 24.dp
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
                .then(if (insets) Modifier.windowInsetsPadding(WindowInsets.ime.union(WindowInsets.navigationBars)) else Modifier),
        ) {
            item(key = "head", contentType = "head") {
                Column(Modifier.padding(horizontal = margin).padding(top = 8.dp)) {
                    page.icon?.takeIf { it.isNotEmpty() }?.let {
                        PageIcon(it, size = 48.dp)
                        Spacer(Modifier.height(12.dp))
                    }
                    LeadField(page)
                }
            }
            item(key = "properties", contentType = "properties") {
                Properties(page, Modifier.padding(horizontal = margin).padding(top = 6.dp))
            }
            item(key = "together", contentType = "together") {
                Box(Modifier.padding(horizontal = margin)) { together() }
            }
            item(key = "space", contentType = "space") {
                Column(Modifier.padding(horizontal = margin)) {
                    page.failure?.let { ErrorText(it, Modifier.padding(top = 12.dp)) }
                    Spacer(Modifier.height(16.dp))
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
                        .background(if (moving) MaterialTheme.colorScheme.surface else Color.Transparent, lifted)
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


/**
 * The title and the head, the page's first paragraph, as one field ([Body.lead]): the first line
 * in Material's headline, the second as body text. Enter types a line break into it, as Apple
 * Notes does.
 */
@Composable
private fun LeadField(page: PageModel) {
    val body = page.body
    val requester = remember { FocusRequester() }
    val heading = MaterialTheme.typography.headlineMedium.copy(color = MaterialTheme.colorScheme.onSurface)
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
    Box {
        BasicTextField(
            state = body.lead,
            inputTransformation = body.leadInput,
            outputTransformation = output,
            textStyle = prose.copy(lineHeight = TextUnit.Unspecified),
            cursorBrush = SolidColor(MaterialTheme.colorScheme.onSurface),
            decorator = TextFieldDecorator { inner ->
                Box {
                    if (body.lead.text.isEmpty()) Text("Untitled", style = heading, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    inner()
                }
            },
            modifier = Modifier.fillMaxWidth().focusRequester(requester).semantics { contentDescription = "Page title" }
                .onPreviewKeyEvent { event ->
                    (event.type == KeyEventType.KeyDown && event.key == Key.Escape && body.slash != null).also { if (it) body.slash = null }
                },
        )
    }
}

/**
 * The one line under the title: when the page was last edited and by whom ("Edited now by Ada" as
 * a co-member's write arrives), and that it is sealed or locked; then its tags as Material input
 * chips in ink.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Properties(page: PageModel, modifier: Modifier) {
    val scope = rememberCoroutineScope()
    val tags = page.meta?.tags.orEmpty()
    Column(modifier) {
        val said = buildList {
            page.edited.value?.let { last ->
                add("Edited ${relative(last.at).replaceFirstChar { c -> c.lowercase() }}${last.by?.let { " by $it" } ?: ""}")
            }
            if (page.private) add("sealed")
            if (page.locked) add("locked")
        }
        if (said.isNotEmpty()) {
            Text(
                said.joinToString(", ").replaceFirstChar { it.uppercase() },
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        if (tags.isNotEmpty()) {
            FlowRow(Modifier.padding(top = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                for (tag in tags) {
                    InputChip(
                        selected = false,
                        onClick = { scope.launch { page.tag(tag, false) } },
                        label = { Text(tag) },
                        trailingIcon = { Glyph(Icon.close, size = 16.dp, description = "Remove $tag") },
                    )
                }
            }
        }
    }
}

/**
 * The page's history: a version at a time, the page's title as it was and, for a savepoint of a
 * shared space, the blocks it kept; under it, in a standard bottom sheet, the strip of versions to
 * slide along, with Restore. A private space's savepoint keeps its blocks sealed for the live
 * blocks alone, so it says what restoring does instead. Which device wrote a version is not known,
 * so the strip draws every version in ink.
 */
@Composable
fun HistoryScreen(workspace: Workspace, page: PageModel) {
    val scope = rememberCoroutineScope()
    val close = {
        page.preview = null
        workspace.back()
    }
    var menu by remember { mutableStateOf(false) }
    Column(Modifier.fillMaxSize()) {
        Bar(navigation = { Close(close) }, title = "History") {
            Box {
                IconButton(onClick = { menu = true }) { Glyph(Icon.more, description = "More") }
                DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                    DropdownMenuItem(text = { Text("Take a savepoint") }, onClick = {
                        menu = false
                        scope.launch {
                            page.savepoint()
                            workspace.notice = Notice("Savepoint taken")
                        }
                    })
                }
            }
        }
        when (val state = page.revisions.state) {
            Live.State.Unloaded -> Waiting(Modifier.weight(1f))
            is Live.State.Failed -> Empty("History didn’t load", state.failure, Modifier.weight(1f), action = "Try again" to page::reopen)
            is Live.State.Ready -> {
                val versions = state.value.page.filter { it.status == "retained" }.sortedBy { it.createdAt }
                if (versions.isEmpty()) {
                    Empty(
                        "No versions yet",
                        "A savepoint keeps the page as it is now, and an edit the server refuses is kept here too.",
                        Modifier.weight(1f),
                        action = "Take a savepoint" to { scope.launch { page.savepoint() } },
                    )
                    return@Column
                }
                val shown = versions.firstOrNull { it.revId == page.preview?.revId } ?: versions.last()
                Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(horizontal = 24.dp)) {
                    Text(titled(shown) ?: page.title.draft.ifEmpty { "Untitled" }, style = MaterialTheme.typography.headlineMedium, color = MaterialTheme.colorScheme.onSurface)
                    Spacer(Modifier.height(12.dp))
                    if (shown.origin == "savepoint" && !shown.deleted && !page.private) {
                        Kept(workspace, page.id, shown.revId)
                    } else {
                        Text(
                            if (shown.origin == "rejected") {
                                "This is the edit as you made it. Restoring it writes it again, now."
                            } else {
                                "This version keeps the page and its blocks as they were then. Restore it to bring them back; the page as it is now stays in history."
                            },
                            style = MaterialTheme.typography.bodyLarge,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
                Versions(versions, shown, select = { page.preview = it }) {
                    scope.launch {
                        page.restore(shown)
                        workspace.back()
                    }
                }
            }
        }
    }
}

/** What the savepoint [revId] kept of the page's body, held while it is shown. */
@Composable
private fun Kept(workspace: Workspace, page: String, revId: String) {
    val kept = remember(revId) { workspace.client.live<List<SavedBlock>>(workspace.scope, "rev:blocks", mapOf("id" to page, "revId" to revId)) }
    DisposableEffect(kept) { onDispose { kept.close() } }
    when (val state = kept.state) {
        Live.State.Unloaded -> Waiting(Modifier.height(120.dp))
        is Live.State.Failed -> ErrorText(state.failure)
        is Live.State.Ready -> Column {
            // A numbered item's place in its run at one depth, as the editor counts it.
            val counts = ArrayList<Int>()
            for (block in state.value) {
                val depth = block.depth.toInt()
                while (counts.size > depth + 1) counts.removeAt(counts.size - 1)
                while (counts.size < depth + 1) counts.add(0)
                counts[depth] = if (block.type == "numberedListItem") counts[depth] + 1 else 0
                KeptItem(block, counts[depth])
            }
        }
    }
}

/** A version's title, when the version holds one. */
private fun titled(revision: Revision): String? {
    val fields = revision.value as? JsonObject
    val title = (fields?.get("sealed") ?: fields?.get("title")) as? JsonPrimitive
    return title?.takeIf { it.isString }?.content?.ifEmpty { "Untitled" }
}

/** The sheet of versions: what the one shown is, the strip to slide along, and Restore. */
@Composable
private fun Versions(versions: List<Revision>, shown: Revision, select: (Revision) -> Unit, restore: () -> Unit) {
    val at = versions.indexOf(shown)
    val ink = MaterialTheme.colorScheme.onSurface
    val faint = MaterialTheme.colorScheme.outlineVariant
    Column(
        Modifier.fillMaxWidth()
            .background(MaterialTheme.colorScheme.surfaceContainerLow, RoundedCornerShape(topStart = Theme.cornerSheet, topEnd = Theme.cornerSheet))
            .windowInsetsPadding(WindowInsets.navigationBars)
            .padding(top = 16.dp, bottom = 16.dp),
    ) {
        Box(Modifier.align(Alignment.CenterHorizontally).size(width = 32.dp, height = 4.dp).background(faint, RoundedCornerShape(2.dp)))
        Column(Modifier.padding(horizontal = 24.dp).padding(top = 18.dp)) {
            Text(
                when (shown.origin) {
                    "rejected" -> "Your edit from ${relative(shown.createdAt).replaceFirstChar { it.lowercase() }}"
                    "savepoint" -> "Savepoint, ${TIME.format(Date(shown.createdAt.toLong()))}"
                    "delete" -> "Before it was deleted"
                    else -> "Version from ${TIME.format(Date(shown.createdAt.toLong()))}"
                },
                style = MaterialTheme.typography.headlineSmall,
                color = MaterialTheme.colorScheme.onSurface,
            )
            Spacer(Modifier.height(6.dp))
            Text(
                if (shown.origin == "rejected") "Not saved. ${shown.reason()}" else "${counted(versions.size, "version")} of this page. Slide along the strip to see another.",
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Spacer(Modifier.height(20.dp))
            Canvas(
                Modifier.fillMaxWidth().height(32.dp)
                    .semantics { contentDescription = "Version ${at + 1} of ${versions.size}" }
                    .pointerInput(versions) {
                        detectTapGestures { select(versions[nearest(it.x, size.width.toFloat(), 6.dp.toPx(), versions.size)]) }
                    }
                    .pointerInput(versions) {
                        detectHorizontalDragGestures { change, _ ->
                            select(versions[nearest(change.position.x, size.width.toFloat(), 6.dp.toPx(), versions.size)])
                        }
                    },
            ) {
                // The ticks run between insets as wide as half the selected pill, so it is whole at either end.
                val inset = 6.dp.toPx()
                val step = if (versions.size == 1) 0f else (size.width - 2 * inset) / (versions.size - 1)
                for (index in versions.indices) {
                    val x = if (versions.size == 1) size.width / 2 else inset + step * index
                    if (index == at) {
                        drawRoundRect(ink, topLeft = Offset(x - 5.dp.toPx(), 0f), size = Size(10.dp.toPx(), size.height), cornerRadius = CornerRadius(5.dp.toPx()), style = Stroke(2.dp.toPx()))
                    } else {
                        val tall = if (versions[index].origin == "rejected") size.height * 0.75f else size.height * 0.5f
                        drawLine(ink, Offset(x, size.height / 2 - tall / 2), Offset(x, size.height / 2 + tall / 2), strokeWidth = 2.dp.toPx())
                    }
                }
            }
            Spacer(Modifier.height(6.dp))
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                Text(relative(versions.first().createdAt), style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                if (versions.size > 1) Text("Latest", style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
        Primary("Restore this version", restore, Modifier.fillMaxWidth().padding(horizontal = 24.dp).padding(top = 20.dp))
    }
}

/** The version nearest [x] on a strip [width] wide whose [count] ticks run between [inset]s. */
private fun nearest(x: Float, width: Float, inset: Float, count: Int): Int =
    if (count == 1) 0 else (((x - inset) / (width - 2 * inset)) * (count - 1) + 0.5f).toInt().coerceIn(0, count - 1)

/** The page's comments in a modal bottom sheet, oldest first, and a field for a new one; a sealed space's sealed. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun CommentsSheet(workspace: Workspace, page: PageModel) {
    val scope = rememberCoroutineScope()
    var draft by remember { mutableStateOf("") }
    val comments = page.comments
    ModalBottomSheet(onDismissRequest = { page.commenting = false }) {
        Column(Modifier.fillMaxWidth().fillMaxHeight(0.75f).imePadding()) {
            Text("Comments", style = MaterialTheme.typography.titleLarge, modifier = Modifier.padding(horizontal = 24.dp).padding(bottom = 8.dp))
            Box(Modifier.weight(1f)) {
                when {
                    comments == null || comments.status == Pages.Status.LoadingFirstPage -> Waiting()
                    comments.results.isEmpty() -> Empty("No comments yet", "Ask a question or leave a note about this page.")
                    else -> LazyColumn(Modifier.fillMaxSize().padding(horizontal = 24.dp), verticalArrangement = Arrangement.spacedBy(16.dp)) {
                        items(comments.results, key = { it.id }) { comment ->
                            Row {
                                PersonMark(comment.author, comment.name, 32.dp)
                                Spacer(Modifier.width(12.dp))
                                Column(Modifier.weight(1f)) {
                                    Text(comment.name, style = MaterialTheme.typography.titleSmall, color = MaterialTheme.colorScheme.onSurface)
                                    Text(relative(comment.created), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                                    Spacer(Modifier.height(4.dp))
                                    Text(comment.text, style = MaterialTheme.typography.bodyLarge, color = MaterialTheme.colorScheme.onSurface)
                                    Row(verticalAlignment = Alignment.CenterVertically) {
                                        TextButton(onClick = { scope.launch { page.react(comment.id) } }) {
                                            Text("👍 ${comment.reactions.toInt().takeIf { it > 0 } ?: ""}".trim())
                                        }
                                        if (comment.author == workspace.user) {
                                            TextButton(onClick = { scope.launch { page.removeComment(comment.id) } }) { Text("Delete") }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                TextField(value = draft, onValueChange = { draft = it }, placeholder = { Text("Add a comment") }, modifier = Modifier.weight(1f), maxLines = 4)
                TextButton(onClick = {
                    val text = draft
                    draft = ""
                    scope.launch { page.comment(text) }
                }, enabled = draft.isNotBlank()) { Text("Post") }
            }
        }
    }
}

/**
 * Material's bottom app bar under the page, over the keyboard while writing: a checklist, text
 * style and a photo, with the pen, which starts a line at the end and, while a block has the
 * cursor, puts the keyboard away. Text style turns the actions into the marks of the selection;
 * blocks selected turn them into what a selection can do.
 */
/**
 * What the bottom bar shows over its tools: the text style tools of [block] (none named: of the
 * block a write is about to add), the link dialog over them, or the turn-into menu over the
 * selection's tools or the style tools. A tool of another block than the focused one shows nothing.
 */
private sealed interface Tool {
    val block: String?

    data object Bar : Tool {
        override val block: String? = null
    }

    data class Style(override val block: String?) : Tool

    data class Link(override val block: String) : Tool

    data class Turn(override val block: String?) : Tool
}

@Composable
private fun PageBottomBar(body: Body, images: Images) {
    val focus = LocalFocusManager.current
    val clipboard = LocalClipboardManager.current
    val block = body.focused?.let(body::block)
    var held by remember { mutableStateOf<Tool>(Tool.Bar) }
    val tool = held.takeIf { it.block == null || it.block == block?.id } ?: Tool.Bar
    val styling = tool != Tool.Bar && tool != Tool.Turn(null)
    val selecting = body.selected.isNotEmpty()
    val kinds = body.slash?.let { slashKinds(it.query) }.orEmpty()
    BottomAppBar(
        windowInsets = WindowInsets.ime.union(WindowInsets.navigationBars).only(WindowInsetsSides.Bottom + WindowInsetsSides.Horizontal),
        actions = {
            Row(Modifier.weight(1f).horizontalScroll(rememberScrollState()), verticalAlignment = Alignment.CenterVertically) {
                when {
                    kinds.isNotEmpty() -> {
                        Row(Modifier.padding(horizontal = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            kinds.forEachIndexed { index, kind ->
                                FilterChip(
                                    selected = index == 0,
                                    onClick = { body.choose(kind.type, kind.props) },
                                    label = { Text(kind.label) },
                                    leadingIcon = { Glyph(kind.icon, size = 18.dp) },
                                )
                            }
                        }
                    }
                    selecting -> {
                        Box {
                            IconButton(onClick = { held = Tool.Turn(null) }) { Glyph(Icon.text, description = "Turn into") }
                            Turn(tool == Tool.Turn(null), close = { held = Tool.Bar }) { kind -> body.turn(kind.type, kind.props) }
                        }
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
                    }
                    styling && block != null -> {
                        IconButton(onClick = { held = Tool.Bar }) { Glyph(Icon.back, description = "Back to the tools") }
                        MarkTools(body, block) { held = Tool.Link(block.id) }
                        IconButton(onClick = { body.outdentLater(block.id) }) { Glyph(R.drawable.ic_format_indent_decrease, description = "Outdent") }
                        IconButton(onClick = { body.indent(block.id) }) { Glyph(R.drawable.ic_format_indent_increase, description = "Indent") }
                        Box {
                            IconButton(onClick = { held = Tool.Turn(block.id) }) { Glyph(Icon.text, description = "Turn into") }
                            Turn(tool == Tool.Turn(block.id), close = { held = Tool.Style(block.id) }) { kind -> body.set(block.id, kind.type, kind.props) }
                        }
                    }
                    else -> {
                        IconButton(onClick = {
                            if (block == null) {
                                body.append("checkListItem")
                            } else {
                                body.set(block.id, if (block.type == "checkListItem") "paragraph" else "checkListItem", emptyMap())
                            }
                        }) { Glyph(R.drawable.ic_checklist, description = "Checklist") }
                        IconButton(onClick = {
                            if (block == null) body.append()
                            held = Tool.Style(block?.id)
                        }) { Glyph(R.drawable.ic_text_fields, description = "Text style") }
                        if (images.enabled) {
                            IconButton(onClick = images.shoot) { Glyph(R.drawable.ic_photo_camera, description = "Take a photo") }
                            IconButton(onClick = images.pick) { Glyph(Icon.image, description = "Add a photo") }
                        }
                    }
                }
            }
        },
        floatingActionButton = if (kinds.isNotEmpty()) null else {
            {
                FloatingActionButton(
                    onClick = {
                        when {
                            selecting -> body.selected.clear()
                            block != null -> focus.clearFocus()
                            else -> body.append()
                        }
                    },
                    elevation = FloatingActionButtonDefaults.bottomAppBarFabElevation(),
                ) {
                    if (selecting || block != null) Glyph(Icon.check, description = "Done") else Glyph(R.drawable.ic_edit, description = "Write")
                }
            }
        },
    )
    if (block != null && tool == Tool.Link(block.id)) {
        var address by remember { mutableStateOf("https://") }
        AlertDialog(
            onDismissRequest = { held = Tool.Style(block.id) },
            title = { Text("Link") },
            text = {
                TextField(
                    value = address,
                    onValueChange = { address = it },
                    label = { Text("Address") },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, imeAction = ImeAction.Done),
                )
            },
            confirmButton = {
                TextButton(onClick = {
                    held = Tool.Style(block.id)
                    body.mark(block, "link", address.trim().ifEmpty { null })
                }) { Text("Link") }
            },
            dismissButton = { TextButton(onClick = { held = Tool.Style(block.id) }) { Text("Cancel") } },
        )
    }
}

/** The kinds a block can turn into, as a menu. */
@Composable
private fun Turn(open: Boolean, close: () -> Unit, choose: (Kind) -> Unit) {
    DropdownMenu(expanded = open, onDismissRequest = close) {
        for (kind in KINDS.filter { it.type != "divider" }) {
            DropdownMenuItem(
                text = { Text(kind.label) },
                leadingIcon = { Glyph(kind.icon, size = 20.dp) },
                onClick = {
                    close()
                    choose(kind)
                },
            )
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

/**
 * The marks of the focused block's selection, and Link. The selection is read in a derived state,
 * so a caret moving with nothing selected, or a selection whose marks stay the same, recomposes
 * neither these nor the bar around them.
 */
@Composable
private fun MarkTools(body: Body, block: Body.Block, link: () -> Unit) {
    val marked by remember(body, block) {
        derivedStateOf(structuralEqualityPolicy()) {
            val selection = block.field.selection
            if (selection.collapsed) null else MARKS.map { (key) -> body.marked(block, key, selection) }
        }
    }
    MARKS.forEachIndexed { index, (key, icon, label) ->
        IconToggleButton(
            checked = marked?.get(index) == true,
            onCheckedChange = { body.mark(block, key, true) },
            enabled = marked != null,
        ) { Glyph(icon, description = label) }
    }
    IconButton(onClick = link, enabled = marked != null) { Glyph(Icon.link, description = "Link") }
}

private val MARKS = listOf(
    Triple("bold", R.drawable.ic_format_bold, "Bold"),
    Triple("italic", R.drawable.ic_format_italic, "Italic"),
    Triple("underline", R.drawable.ic_format_underlined, "Underline"),
    Triple("strike", R.drawable.ic_format_strikethrough, "Strikethrough"),
    Triple("code", R.drawable.ic_code, "Code"),
)

private val EMOJI = listOf("📄", "📝", "📌", "📚", "🗂️", "🧭", "🚀", "💡", "✅", "🎯", "🛠️", "🔒", "🌱", "🍳", "✈️", "🎨", "📈", "🧪")

