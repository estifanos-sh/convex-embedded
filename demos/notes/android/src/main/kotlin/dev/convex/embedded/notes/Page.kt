package dev.convex.embedded.notes

import android.content.Context
import android.graphics.ImageDecoder
import android.net.Uri
import android.provider.OpenableColumns
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.core.animateIntAsState
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.isImeVisible
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.TextFieldDecorator
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.IconButton
import androidx.compose.material3.IconToggleButton
import androidx.compose.material3.InputChip
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SheetValue
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.TopAppBarScrollBehavior
import androidx.compose.material3.VerticalDivider
import androidx.compose.material3.rememberBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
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
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.compose.ui.zIndex
import androidx.core.content.FileProvider
import androidx.lifecycle.compose.collectAsStateWithLifecycle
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

@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
fun PageScreen(workspace: Workspace, page: PageModel) {
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    val scrollBehavior = TopAppBarDefaults.pinnedScrollBehavior()

    val pick = rememberLauncherForActivityResult(ActivityResultContracts.PickVisualMedia()) { uri ->
        if (uri != null) {
            scope.launch {
                picked(context, uri)?.let { page.body.image(it.bytes, it.preview, it.name, it.type) }
                    ?: workspace.showNotice(Notice(UNREADABLE))
            }
        }
    }
    val photo = remember { camera(context) }
    val shoot = rememberLauncherForActivityResult(ActivityResultContracts.TakePicture()) { taken ->
        if (taken) {
            scope.launch {
                picked(context, photo)?.let {
                    page.body.image(it.bytes, it.preview, "Photo ${STAMP.format(Date())}.jpg", it.type)
                } ?: workspace.showNotice(Notice(UNREADABLE))
            }
        }
    }
    val images = remember(pick, shoot, photo, page.isPrivate) {
        Images(
            pick = { pick.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly)) },
            shoot = { shoot.launch(photo) },
            enabled = !page.isPrivate,
        )
    }

    val phase by page.phase.collectAsStateWithLifecycle()
    val overlay by page.overlay.collectAsStateWithLifecycle()
    val spacesState by workspace.spaces.state.collectAsStateWithLifecycle()
    val spaceHeld by workspace.space(page.space).heldFlow().collectAsStateWithLifecycle()

    val spaceEntry = remember(spacesState, spaceHeld, page.space) {
        spacesState.items.firstOrNull { it.space.id == page.space } ?: spaceHeld.valueOrNull
    }
    val keysState by workspace.keys.state.collectAsStateWithLifecycle()
    val memberCanEdit = spaceEntry?.editable(keysState.valueOrNull) != false
    val memberCanWrite = spaceEntry?.writable != false
    val readyPhase = phase as? PagePhase.Ready
    val editable = memberCanEdit && readyPhase?.locked != true

    val focus by page.body.focus.collectAsStateWithLifecycle()
    val focusTarget by page.body.focusTarget.collectAsStateWithLifecycle()
    val selected by page.body.selected.collectAsStateWithLifecycle()
    val imeVisible = WindowInsets.isImeVisible
    val showToolbar = editable && readyPhase != null &&
        (imeVisible || focus != Focus.Away || focusTarget != null || selected.isNotEmpty())

    Column(
        Modifier
            .fillMaxSize()
            .nestedScroll(scrollBehavior.nestedScrollConnection),
    ) {
        PageBar(
            workspace = workspace,
            page = page,
            ready = readyPhase,
            memberCanWrite = memberCanWrite,
            writable = memberCanWrite && readyPhase?.locked != true,
            scrollBehavior = scrollBehavior,
        )
        Box(Modifier.weight(1f).fillMaxWidth()) {
            when (val current = phase) {
                PagePhase.Asked -> Waiting()
                is PagePhase.Sealed -> Centered {
                    Column(verticalArrangement = Arrangement.spacedBy(16.dp)) {
                        SealedRow(kind = current.kind)
                        if (current.kind == SealedKind.LockedDevice) {
                            Primary("Add this phone", { workspace.go(Route.Locked) }, compact = true)
                        }
                    }
                }
                is PagePhase.Unavailable -> Empty(
                    "This page didn’t open",
                    current.failure,
                    action = "Try again" to page::reopen,
                )
                is PagePhase.Ready -> Editor(
                    workspace = workspace,
                    page = page,
                    ready = current,
                    editable = editable,
                    padBottomInsets = !showToolbar,
                )
            }
        }
        if (showToolbar) {
            EditorToolbar(page.body, images)
        }
    }

    when (val sheet = overlay) {
        PageOverlay.None -> Unit
        is PageOverlay.Comments -> CommentsSheet(workspace, page, sheet)
        PageOverlay.Share -> ShareDialog(workspace, page.space, close = page::closeOverlay)
        PageOverlay.IconPicker -> IconSheet(page, currentIcon = readyPhase?.icon, close = page::closeOverlay)
        is PageOverlay.Tags -> TagsSheet(page, tags = readyPhase?.tags.orEmpty(), draft = sheet.draft)
        PageOverlay.ConfirmTrash -> AlertDialog(
            onDismissRequest = page::closeOverlay,
            title = { Text("Move to Trash?") },
            text = {
                Text("${page.title.draft.ifEmpty { "Untitled" }} and its subpages will move to Trash for 30 days.")
            },
            confirmButton = {
                TextButton(
                    onClick = {
                        page.closeOverlay()
                        scope.launch { workspace.trashPage(page.id) }
                    },
                ) {
                    Text("Move to Trash", color = MaterialTheme.colorScheme.error)
                }
            },
            dismissButton = { TextButton(onClick = page::closeOverlay) { Text("Cancel") } },
        )
    }
}

@Composable
private fun Centered(content: @Composable () -> Unit) {
    Box(
        Modifier.fillMaxSize().padding(horizontal = 20.dp, vertical = 16.dp),
        contentAlignment = Alignment.TopStart,
    ) {
        Box(Modifier.widthIn(max = Theme.layoutColumn)) { content() }
    }
}

/**
 * Scrolls the item at `index` into view by the distance it lies outside the viewport, and not at
 * all while it is wholly in it: a block Enter made below the last line lands at the bottom, never
 * at the top. An item not laid out is first scrolled to (which lays it out at the top), then moved
 * down to the bottom when it lay below the rows shown.
 */
private suspend fun reveal(list: LazyListState, index: Int) {
    val shown = list.layoutInfo.visibleItemsInfo
    val below = shown.isNotEmpty() && index > shown.last().index
    if (shown.none { it.index == index }) list.scrollToItem(index)
    val info = list.layoutInfo
    val item = info.visibleItemsInfo.firstOrNull { it.index == index } ?: return
    val top = info.viewportStartOffset + info.beforeContentPadding
    val bottom = info.viewportEndOffset - info.afterContentPadding
    val end = item.offset + item.size
    when {
        below || end > bottom -> list.scrollBy(minOf(end - bottom, item.offset - top).toFloat())
        item.offset < top -> list.scrollBy((item.offset - top).toFloat())
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun PageBar(
    workspace: Workspace,
    page: PageModel,
    ready: PagePhase.Ready?,
    memberCanWrite: Boolean,
    writable: Boolean,
    scrollBehavior: TopAppBarScrollBehavior,
) {
    val scope = rememberCoroutineScope()
    var menu by remember { mutableStateOf(false) }
    val pinnedSet by workspace.pinned.collectAsStateWithLifecycle()
    val isPinned = page.id in pinnedSet
    val locked = ready?.locked == true

    AppTopBar(
        navigation = { Back(workspace) },
        scrollBehavior = scrollBehavior,
        actions = {
            IconButton(onClick = { page.openOverlay(PageOverlay.Share) }) {
                Glyph(Icon.shared, description = "Members")
            }
            IconButton(onClick = { workspace.go(Route.History(page.id, page.space)) }) {
                Glyph(Icon.history, description = "History")
            }
            Box {
                IconButton(onClick = { menu = true }) { Glyph(Icon.more, description = "More") }
                DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                    DropdownMenuItem(
                        text = { Text(if (isPinned) "Remove from favorites" else "Add to favorites") },
                        leadingIcon = { Glyph(if (isPinned) Icon.favorited else Icon.favorite, size = 20.dp) },
                        onClick = {
                            menu = false
                            scope.launch { workspace.pin(page.id) }
                        },
                    )
                    DropdownMenuItem(
                        text = { Text("Comments") },
                        leadingIcon = { Glyph(Icon.comment, size = 20.dp) },
                        onClick = {
                            menu = false
                            page.openComments()
                        },
                    )
                    if (writable) {
                        DropdownMenuItem(
                            text = { Text("Icon") },
                            leadingIcon = { Glyph(Icon.reaction, size = 20.dp) },
                            onClick = {
                                menu = false
                                page.openOverlay(PageOverlay.IconPicker)
                            },
                        )
                        DropdownMenuItem(
                            text = { Text("Tags") },
                            leadingIcon = { Glyph(Icon.tag, size = 20.dp) },
                            onClick = {
                                menu = false
                                page.openOverlay(PageOverlay.Tags())
                            },
                        )
                    }
                    if (memberCanWrite) {
                        DropdownMenuItem(
                            text = { Text(if (locked) "Unlock" else "Lock") },
                            leadingIcon = { if (locked) Glyph(R.drawable.ic_lock_open, size = 20.dp) else Glyph(Icon.locked, size = 20.dp) },
                            onClick = {
                                menu = false
                                scope.launch { page.lock(!locked) }
                            },
                        )
                        HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
                        DropdownMenuItem(
                            text = { Text("Move to Trash", color = MaterialTheme.colorScheme.error) },
                            leadingIcon = {
                                Glyph(Icon.trash, size = 20.dp, tint = MaterialTheme.colorScheme.error)
                            },
                            onClick = {
                                menu = false
                                page.openOverlay(PageOverlay.ConfirmTrash)
                            },
                        )
                    }
                }
            }
        },
    )
}

@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
private fun IconSheet(page: PageModel, currentIcon: String?, close: () -> Unit) {
    val scope = rememberCoroutineScope()
    ModalBottomSheet(
        onDismissRequest = close,
        sheetState = rememberBottomSheetState(SheetValue.Hidden, setOf(SheetValue.Hidden, SheetValue.Expanded)),
    ) {
        Column(Modifier.padding(horizontal = 24.dp).padding(bottom = 24.dp)) {
            Text("Icon", style = MaterialTheme.typography.titleLarge)
            Spacer(Modifier.height(16.dp))
            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(4.dp),
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                for (emoji in EMOJI) {
                    IconButton(
                        onClick = { scope.launch { page.setIcon(emoji) } },
                        modifier = Modifier.size(48.dp),
                    ) {
                        Text(emoji, style = MaterialTheme.typography.headlineSmall)
                    }
                }
            }
            if (!currentIcon.isNullOrEmpty()) {
                TextButton(
                    onClick = { scope.launch { page.setIcon(null) } },
                    modifier = Modifier.padding(top = 8.dp),
                ) {
                    Text("Remove icon")
                }
            }
        }
    }
}

/** The page's tags as input chips, each removable, and a field that adds one and stays open. */
@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
private fun TagsSheet(page: PageModel, tags: List<String>, draft: String) {
    val scope = rememberCoroutineScope()
    val submit = { scope.launch { page.submitTag() } }
    ModalBottomSheet(
        onDismissRequest = page::closeOverlay,
        sheetState = rememberBottomSheetState(SheetValue.Hidden, setOf(SheetValue.Hidden, SheetValue.Expanded)),
    ) {
        Column(
            Modifier
                .imePadding()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 24.dp)
                .padding(bottom = 24.dp),
        ) {
            Text("Tags", style = MaterialTheme.typography.titleLarge)
            if (tags.isNotEmpty()) {
                FlowRow(
                    Modifier.padding(top = 16.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    for (tag in tags.sorted()) {
                        InputChip(
                            selected = false,
                            onClick = { scope.launch { page.tag(tag, false) } },
                            label = { Text(tag) },
                            trailingIcon = { Glyph(Icon.close, size = 18.dp, description = "Remove $tag") },
                        )
                    }
                }
            }
            OutlinedTextField(
                value = draft,
                onValueChange = page::updateTagDraft,
                placeholder = { Text("Add a tag") },
                singleLine = true,
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
                keyboardActions = KeyboardActions(onDone = { submit() }),
                trailingIcon = {
                    IconButton(onClick = { submit() }, enabled = draft.isNotBlank()) {
                        Glyph(Icon.new, description = "Add")
                    }
                },
                modifier = Modifier.fillMaxWidth().padding(top = 16.dp),
            )
        }
    }
}

@Composable
private fun Editor(
    workspace: Workspace,
    page: PageModel,
    ready: PagePhase.Ready,
    editable: Boolean,
    padBottomInsets: Boolean,
) {
    val body = page.body
    val list = rememberLazyListState()
    val lifted = RoundedCornerShape(Theme.radiusMedium)
    val dragged = remember { mutableFloatStateOf(0f) }

    val entries by body.entries.collectAsStateWithLifecycle()
    val draggingId by body.dragging.collectAsStateWithLifecycle()
    val uploads by body.uploads.collectAsStateWithLifecycle()
    val focusTarget by body.focusTarget.collectAsStateWithLifecycle()
    val writeFailure by page.failure.collectAsStateWithLifecycle()

    val pending = remember(uploads) { uploads.groupBy { it.after } }
    val headCount = 1 + (pending[null]?.size ?: 0)

    val lift by remember(entries, draggingId, list, headCount) {
        derivedStateOf(structuralEqualityPolicy()) {
            val key = draggingId ?: return@derivedStateOf null
            val from = entries.indexOfFirst { it.key == key }
            if (from < 0) return@derivedStateOf null
            val items = list.layoutInfo.visibleItemsInfo
            val held = items.firstOrNull { it.index == headCount + from } ?: return@derivedStateOf null
            val center = held.offset + held.size / 2 + dragged.floatValue
            val others = items.filter {
                it.index >= headCount && it.index < headCount + entries.size && it.index != held.index
            }
            val above = others.lastOrNull { it.offset + it.size / 2 < center }?.index
                ?: (minOf(held.index, others.firstOrNull()?.index ?: held.index) - 1)
            Lift(from, held.size, above - headCount)
        }
    }

    val lifting = remember(body) {
        { key: String, first: Boolean, delta: Float ->
            if (first) {
                body.startDrag(key)
                dragged.floatValue = delta
            } else {
                dragged.floatValue += delta
            }
        }
    }

    val dropping = remember(body, entries) {
        { key: String ->
            lift?.let { currentLift ->
                val moved = entries.getOrNull(currentLift.from)
                if (body.dragging.value == key && moved?.key == key && currentLift.above != currentLift.from - 1) {
                    body.move(moved.id, entries.getOrNull(currentLift.above), entries.getOrNull(currentLift.above + 1))
                }
            }
            body.endDrag()
            dragged.floatValue = 0f
        }
    }

    LaunchedEffect(focusTarget) {
        val target = focusTarget
        if (target is FocusTarget.BlockAt) {
            val at = entries.indexOfFirst { body.block(it.id)?.key == target.key }
            if (at >= 0) reveal(list, at + headCount)
        } else if (target is FocusTarget.TitleAt) {
            if (list.firstVisibleItemIndex > 0) list.scrollToItem(0)
        }
    }

    Box(Modifier.fillMaxSize(), contentAlignment = Alignment.TopCenter) {
        LazyColumn(
            state = list,
            modifier = Modifier
                .widthIn(max = Theme.layoutColumn + 40.dp)
                .fillMaxSize()
                .then(
                    if (padBottomInsets) {
                        Modifier.windowInsetsPadding(WindowInsets.navigationBars)
                    } else {
                        Modifier
                    },
                ),
            contentPadding = PaddingValues(bottom = if (editable) 96.dp else 32.dp),
        ) {
            item(key = "header", contentType = "header") {
                PageHeader(
                    workspace = workspace,
                    page = page,
                    ready = ready,
                    editable = editable,
                    writeFailure = writeFailure,
                )
            }
            pending[null]?.let { topUploads ->
                items(topUploads, key = { it.token }) { UploadItem(it, 0) }
            }
            itemsIndexed(
                entries,
                key = { _, entry -> entry.key },
                contentType = { _, entry ->
                    body.block(entry.id)?.row?.let { row -> if (row.line) "text" else row.type } ?: "text"
                },
            ) { index, entry ->
                val moving = draggingId == entry.key
                val shift = lift?.let { currentLift ->
                    when {
                        index > currentLift.from && index <= currentLift.above -> -currentLift.size
                        index < currentLift.from && index > currentLift.above -> currentLift.size
                        else -> 0
                    }
                } ?: 0
                val parted by animateIntAsState(shift, label = "parted")
                BlockItem(
                    body = body,
                    entry = entry,
                    editable = editable,
                    lift = lifting,
                    drop = dropping,
                    modifier = Modifier
                        .zIndex(if (moving) 1f else 0f)
                        .graphicsLayer {
                            translationY = if (moving) dragged.floatValue else parted.toFloat()
                            shadowElevation = if (moving) Theme.elevationE2Blur.toPx() else 0f
                            shape = lifted
                        }
                        .background(if (moving) MaterialTheme.colorScheme.surfaceContainer else Color.Transparent, lifted),
                )
                pending[entry.id]?.forEach { UploadItem(it, entry.depth) }
            }
            if (editable) {
                item(key = "end", contentType = "end") {
                    BodyEnd(body)
                }
            }
        }
    }
}

/**
 * The line under the title: when the page was last edited and by whom, and its states. Its own
 * composable, since `pages:edited` answers anew on every keystroke in any of the page's blocks and
 * `pages:get` on every title keystroke: they recompose this line, not the header.
 */
@Composable
private fun EditedLine(page: PageModel, locked: Boolean) {
    val editedState by page.edited.state.collectAsStateWithLifecycle()
    val entryState by page.entry.state.collectAsStateWithLifecycle()
    val metaParts = buildList {
        val lastAt = editedState.valueOrNull
        if (lastAt != null) {
            val whenText = relative(lastAt.at).replaceFirstChar { it.lowercase() }
            val byText = lastAt.by?.let { " by $it" }.orEmpty()
            add("Edited $whenText$byText")
        } else {
            entryState.valueOrNull?.page?.updatedAt?.let {
                add("Edited ${relative(it).replaceFirstChar { first -> first.lowercase() }}")
            }
        }
        if (page.isPrivate) add("Sealed")
        if (locked) add("Locked")
    }

    Box(Modifier.heightIn(min = 20.dp), contentAlignment = Alignment.CenterStart) {
        Text(
            metaParts.joinToString(" · "),
            style = MaterialTheme.typography.labelMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun PageHeader(
    workspace: Workspace,
    page: PageModel,
    ready: PagePhase.Ready,
    editable: Boolean,
    writeFailure: Failure?,
) {
    val focusTarget by page.body.focusTarget.collectAsStateWithLifecycle()
    val requester = remember { FocusRequester() }
    val scope = rememberCoroutineScope()
    val clipboard = LocalClipboard.current

    LaunchedEffect(focusTarget) {
        val target = focusTarget
        if (target is FocusTarget.TitleAt) {
            val len = page.titleField.text.length
            val clamped = target.offset.coerceIn(0, len)
            page.titleField.edit { selection = TextRange(clamped) }
            requester.requestFocus()
            page.body.consumeFocus(target)
        }
    }

    Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp)) {
        Together(workspace, page.space)
        writeFailure?.let { ErrorText(it, Modifier.padding(bottom = 8.dp)) }
        val refusal by page.refusal.collectAsStateWithLifecycle()
        refusal?.let { refused ->
            val kept = refused.kept()
            val dismiss = "Dismiss" to { scope.launch { workspace.dismiss(refused) }; Unit }
            NoticeCard(
                title = "Your edit wasn’t saved",
                line = kept?.let { "${refused.line()}\n\n$it" } ?: refused.line(),
                code = refused.unexplained(),
                action = kept?.let { "Copy" to { scope.launch { clipboard.setClipEntry(plainClip(it)) }; Unit } }
                    ?: ("Review" to { page.review(refused) }),
                other = dismiss,
            )
        }

        EditedLine(page, locked = ready.locked)

        if (ready.tags.isNotEmpty()) {
            FlowRow(
                Modifier.padding(top = 6.dp),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                for (tag in ready.tags) {
                    Surface(shape = CircleShape, color = MaterialTheme.colorScheme.surfaceContainerHigh) {
                        Text(
                            tag,
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.padding(horizontal = 10.dp, vertical = 3.dp),
                        )
                    }
                }
            }
        }

        val titleStyle = MaterialTheme.typography.headlineSmall.copy(
            fontWeight = FontWeight.SemiBold,
            color = MaterialTheme.colorScheme.onSurface,
        )
        Row(
            Modifier.fillMaxWidth().padding(top = 6.dp, bottom = 8.dp),
            verticalAlignment = Alignment.Top,
        ) {
            val icon = ready.icon
            if (!icon.isNullOrEmpty()) {
                Box(
                    Modifier
                        .padding(end = 10.dp, top = 2.dp)
                        .clip(RoundedCornerShape(8.dp))
                        .clickable(enabled = editable) { page.openOverlay(PageOverlay.IconPicker) },
                    contentAlignment = Alignment.Center,
                ) {
                    PageIcon(icon, size = 26.dp)
                }
            }
            BasicTextField(
                state = page.titleField,
                inputTransformation = page.titleInput,
                readOnly = !editable,
                textStyle = titleStyle,
                cursorBrush = SolidColor(MaterialTheme.colorScheme.primary),
                decorator = TextFieldDecorator { inner ->
                    Box {
                        if (page.titleField.text.isEmpty()) {
                            Text(
                                "Untitled",
                                style = titleStyle,
                                color = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.45f),
                            )
                        }
                        inner()
                    }
                },
                modifier = Modifier
                    .weight(1f)
                    .focusRequester(requester)
                    .onFocusChanged { page.body.onTitleFocus(it.isFocused) }
                    .semantics { contentDescription = "Page title" },
            )
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun HistoryScreen(workspace: Workspace, page: PageModel, previewId: RevisionId?) {
    val scope = rememberCoroutineScope()
    var menu by remember { mutableStateOf(false) }
    val revisionsState by page.revisions.state.collectAsStateWithLifecycle()
    val refusedState by page.refused.state.collectAsStateWithLifecycle()
    val spacesState by workspace.spaces.state.collectAsStateWithLifecycle()
    val spaceHeld by workspace.space(page.space).heldFlow().collectAsStateWithLifecycle()
    val keysState by workspace.keys.state.collectAsStateWithLifecycle()
    val editable = (spacesState.items.firstOrNull { it.space.id == page.space } ?: spaceHeld.valueOrNull)
        ?.editable(keysState.valueOrNull) == true

    Column(Modifier.fillMaxSize()) {
        AppTopBar(navigation = { Close(workspace::back) }, title = "History") {
            if (editable) Box {
                IconButton(onClick = { menu = true }) { Glyph(Icon.more, description = "More") }
                DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                    DropdownMenuItem(
                        text = { Text("Take a savepoint") },
                        onClick = {
                            menu = false
                            scope.launch { page.savepoint() }
                        },
                    )
                }
            }
        }
        when (val state = revisionsState) {
            QueryState.Asked -> Waiting(Modifier.weight(1f))
            is QueryState.Failed -> Empty(
                "History didn’t load",
                state.failure,
                Modifier.weight(1f),
                action = "Try again" to page::reopen,
            )
            is QueryState.Ready -> {
                val versions = state.value.page.filter { it.status == "retained" }.sortedBy { it.createdAt }
                if (versions.isEmpty() && refusedState is PagesState.LoadingFirst) {
                    Waiting(Modifier.weight(1f))
                    return@Column
                }
                if (versions.isEmpty() && refusedState.items.isNotEmpty()) {
                    Column(Modifier.weight(1f).verticalScroll(rememberScrollState())) { RefusedEdits(page.refused) }
                    return@Column
                }
                if (versions.isEmpty()) {
                    Empty(
                        "No versions yet",
                        "Savepoints, and edits that weren’t saved, appear here.",
                        Modifier.weight(1f),
                        action = if (editable) "Take a savepoint" to { scope.launch { page.savepoint() } } else null,
                    )
                    return@Column
                }
                val shown = versions.firstOrNull { it.revId == previewId } ?: versions.last()
                Column(
                    Modifier
                        .weight(1f)
                        .verticalScroll(rememberScrollState())
                        .padding(horizontal = 20.dp, vertical = 12.dp),
                ) {
                    Text(
                        titled(shown) ?: page.title.draft.ifEmpty { "Untitled" },
                        style = MaterialTheme.typography.headlineSmall.copy(fontWeight = FontWeight.SemiBold),
                        color = MaterialTheme.colorScheme.onSurface,
                    )
                    Spacer(Modifier.height(12.dp))
                    if (shown.origin == "savepoint" && !shown.deleted && !page.isPrivate) {
                        Kept(workspace, page.id, shown.revId)
                    } else {
                        Text(
                            if (shown.origin == "rejected") {
                                "This is the edit as you made it. Restoring writes it again now."
                            } else {
                                "Restore brings back this version while keeping the current page in history."
                            },
                            style = MaterialTheme.typography.bodyLarge,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    RefusedEdits(page.refused)
                }
                Versions(
                    versions = versions,
                    shown = shown,
                    select = { workspace.updateHistoryPreview(page.id, page.space, it.revId) },
                    restore = if (editable) {
                        {
                            scope.launch {
                                page.restore(shown)
                                workspace.back()
                            }
                        }
                    } else {
                        null
                    },
                )
            }
        }
    }
}

/**
 * Every edit of the page and its blocks the deployment refused, dismissed or not: when, why, and the
 * text it kept, to copy.
 */
@Composable
private fun RefusedEdits(refused: Pages<Unsaved>) {
    val state by refused.state.collectAsStateWithLifecycle()
    val scope = rememberCoroutineScope()
    val clipboard = LocalClipboard.current
    for (refusal in state.items) key(refusal.revId) {
        Column(Modifier.padding(horizontal = 20.dp, vertical = 12.dp)) {
            Text(refusal.title(), style = MaterialTheme.typography.titleMedium, color = MaterialTheme.colorScheme.onSurface)
            Text(
                "${relative(refusal.createdAt)}. ${refusal.reason()}",
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            refusal.kept()?.let { kept ->
                Text(kept, style = MaterialTheme.typography.bodyLarge, color = MaterialTheme.colorScheme.onSurface)
                TextButton(
                    onClick = { scope.launch { clipboard.setClipEntry(plainClip(kept)) } },
                    contentPadding = PaddingValues(0.dp),
                ) { Text("Copy") }
            }
            refusal.unexplained()?.let { Details(it) }
        }
    }
    MoreRow("Show earlier edits", refused, ListItemDefaults.colors())
}

@Composable
private fun Kept(workspace: Workspace, page: PageId, revId: RevisionId) {
    val kept = remember(revId) {
        workspace.client.live<List<SavedBlock>>(
            workspace.scope,
            "rev:blocks",
            mapOf("id" to page.raw, "revId" to revId.raw),
        )
    }
    DisposableEffect(kept) { onDispose { kept.close() } }
    val state by kept.state.collectAsStateWithLifecycle()
    when (val current = state) {
        QueryState.Asked -> Waiting(Modifier.height(120.dp))
        is QueryState.Failed -> ErrorText(current.failure)
        is QueryState.Ready -> Column {
            val counts = ArrayList<Int>()
            for (block in current.value) {
                val depth = block.depth.toInt()
                while (counts.size > depth + 1) counts.removeAt(counts.size - 1)
                while (counts.size < depth + 1) counts.add(0)
                counts[depth] = if (block.type == "numberedListItem") counts[depth] + 1 else 0
                KeptItem(block, counts[depth])
            }
        }
    }
}

private fun titled(revision: Revision): String? {
    val kept = (revision.value as? JsonObject)?.get("title")
    val title = when {
        envelope(kept) != null -> LOCKED
        kept is JsonPrimitive -> kept.content.takeIf { kept.isString }
        else -> null
    }
    return title?.ifEmpty { "Untitled" }
}

@Composable
private fun Versions(
    versions: List<Revision>,
    shown: Revision,
    select: (Revision) -> Unit,
    restore: (() -> Unit)?,
) {
    val at = versions.indexOf(shown)
    val ink = MaterialTheme.colorScheme.onSurface
    val faint = MaterialTheme.colorScheme.outlineVariant
    Column(
        Modifier
            .fillMaxWidth()
            .background(
                MaterialTheme.colorScheme.surfaceContainerLow,
                RoundedCornerShape(topStart = Theme.cornerSheet, topEnd = Theme.cornerSheet),
            )
            .windowInsetsPadding(WindowInsets.navigationBars)
            .padding(vertical = 16.dp),
    ) {
        Box(
            Modifier
                .align(Alignment.CenterHorizontally)
                .size(width = 32.dp, height = 4.dp)
                .background(faint, RoundedCornerShape(2.dp)),
        )
        Column(Modifier.padding(horizontal = 24.dp).padding(top = 18.dp)) {
            Text(
                when (shown.origin) {
                    "rejected", "replaced" -> "Edit from ${relative(shown.createdAt).replaceFirstChar { it.lowercase() }}"
                    "savepoint" -> "Savepoint, ${TIME.format(Date(shown.createdAt.toLong()))}"
                    "delete" -> "Before deletion"
                    else -> "Version from ${TIME.format(Date(shown.createdAt.toLong()))}"
                },
                style = MaterialTheme.typography.titleLarge,
                color = MaterialTheme.colorScheme.onSurface,
            )
            Spacer(Modifier.height(4.dp))
            Text(
                when (shown.origin) {
                    "rejected" -> "Not saved. ${shown.reason()}"
                    "replaced" -> "Saved, but not as you typed it, since the page had changed."
                    else -> "${counted(versions.size, "version")} · slide to inspect"
                },
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            if (shown.origin == "rejected") shown.unexplained()?.let { Details(it) }
            Spacer(Modifier.height(18.dp))
            Canvas(
                Modifier
                    .fillMaxWidth()
                    .height(32.dp)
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
                val inset = 6.dp.toPx()
                val step = if (versions.size == 1) 0f else (size.width - 2 * inset) / (versions.size - 1)
                for (index in versions.indices) {
                    val x = if (versions.size == 1) size.width / 2 else inset + step * index
                    if (index == at) {
                        drawRoundRect(
                            ink,
                            topLeft = Offset(x - 5.dp.toPx(), 0f),
                            size = Size(10.dp.toPx(), size.height),
                            cornerRadius = CornerRadius(5.dp.toPx()),
                            style = Stroke(2.dp.toPx()),
                        )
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
        if (restore != null) Primary("Restore this version", restore, Modifier.fillMaxWidth().padding(horizontal = 24.dp).padding(top = 18.dp))
    }
}

private fun nearest(x: Float, width: Float, inset: Float, count: Int): Int =
    if (count == 1) 0 else (((x - inset) / (width - 2 * inset)) * (count - 1) + 0.5f).toInt().coerceIn(0, count - 1)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun CommentsSheet(workspace: Workspace, page: PageModel, sheet: PageOverlay.Comments) {
    val scope = rememberCoroutineScope()
    val commentsState by sheet.list.state.collectAsStateWithLifecycle()
    val keysState by workspace.keys.state.collectAsStateWithLifecycle()
    val locked = keysState.valueOrNull?.locked == true
    ModalBottomSheet(onDismissRequest = page::closeOverlay) {
        Column(Modifier.fillMaxWidth().fillMaxHeight(0.75f).imePadding()) {
            Text(
                "Comments",
                style = MaterialTheme.typography.titleLarge,
                modifier = Modifier.padding(horizontal = 24.dp).padding(bottom = 8.dp),
            )
            Box(Modifier.weight(1f)) {
                when (val current = commentsState) {
                    PagesState.LoadingFirst -> Waiting()
                    is PagesState.FailedFirst -> Empty("Comments didn’t load", current.failure)
                    is PagesState.Loaded -> if (current.rows.isEmpty() && current.isExhausted) {
                        Empty("No comments yet", "Leave a note about this page.")
                    } else {
                        LazyColumn(
                            Modifier.fillMaxSize().padding(horizontal = 24.dp),
                            verticalArrangement = Arrangement.spacedBy(16.dp),
                        ) {
                            items(current.rows, key = { it.id.raw }) { comment ->
                                Row {
                                    PersonMark(comment.author, comment.name, 32.dp)
                                    Spacer(Modifier.width(12.dp))
                                    Column(Modifier.weight(1f)) {
                                        Row(
                                            verticalAlignment = Alignment.CenterVertically,
                                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                                        ) {
                                            Text(comment.name, style = MaterialTheme.typography.titleSmall, color = MaterialTheme.colorScheme.onSurface)
                                            Text(relative(comment.created), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                                        }
                                        Spacer(Modifier.height(4.dp))
                                        Text(comment.text, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurface)
                                        Row(verticalAlignment = Alignment.CenterVertically) {
                                            TextButton(onClick = { scope.launch { page.react(comment.id) } }) {
                                                Text("👍 ${comment.reactions.toInt().takeIf { it > 0 } ?: ""}".trim())
                                            }
                                            if (comment.author == workspace.user) {
                                                TextButton(onClick = { scope.launch { page.removeComment(comment.id) } }) {
                                                    Text("Delete")
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            if (current.tail.ahead) {
                                item(key = "more") { Further(current.pages, current.tail, sheet.list::loadMore) }
                            } else if (current.tail is PagesState.Tail.FailedMore) {
                                item(key = "more") { MoreRow("More comments", sheet.list, cardItemColors()) }
                            }
                        }
                    }
                }
            }
            val kept by sheet.draft.state.collectAsStateWithLifecycle()
            when (val held = kept) {
                is QueryState.Ready -> if (locked) Unit else CommentComposer(page, held.value)
                QueryState.Asked, is QueryState.Failed -> Unit
            }
        }
    }
}

/**
 * The field a comment is typed in, opened with this device's unsent draft of the page and keeping
 * each change as it (`local/comments`), so a relaunch shows what was typed, offline too.
 */
@Composable
private fun CommentComposer(page: PageModel, kept: String) {
    val scope = rememberCoroutineScope()
    var draft by remember(page.id) { mutableStateOf(kept) }
    val edit = { body: String ->
        draft = body
        page.keepDraft(body)
    }
    Row(
        Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        OutlinedTextField(
            value = draft,
            onValueChange = { edit(it) },
            placeholder = { Text("Add a comment") },
            shape = MaterialTheme.shapes.medium,
            modifier = Modifier.weight(1f),
            maxLines = 4,
        )
        TextButton(
            onClick = {
                val text = draft.trim()
                if (text.isNotEmpty()) {
                    edit("")
                    scope.launch { if (!page.comment(text)) edit(text) }
                }
            },
            enabled = draft.isNotBlank(),
        ) {
            Text("Post")
        }
    }
}

private sealed interface ToolbarPopover {
    data object None : ToolbarPopover

    /** Open over the block keyed `key`, which names it while its id moves. */
    data class TurnBlock(val key: String) : ToolbarPopover

    data object TurnSelection : ToolbarPopover

    data class LinkDialog(val key: String) : ToolbarPopover
}

@Composable
private fun EditorToolbar(body: Body, images: Images) {
    val focusManager = LocalFocusManager.current
    val clipboard = LocalClipboard.current
    val scope = rememberCoroutineScope()
    val focus by body.focus.collectAsStateWithLifecycle()
    val focusedId = focus.block
    val selected by body.selected.collectAsStateWithLifecycle()
    val slash by body.slash.collectAsStateWithLifecycle()
    val entries by body.entries.collectAsStateWithLifecycle()

    val block = remember(focusedId) { focusedId?.let(body::block) }
    var popover by remember { mutableStateOf<ToolbarPopover>(ToolbarPopover.None) }
    val kinds = remember(slash, images.enabled) {
        slash?.let { slashKinds(it.query) }.orEmpty().filter { it.type != "image" || images.enabled }
    }
    val selecting = selected.isNotEmpty()

    Surface(
        color = MaterialTheme.colorScheme.surfaceContainer,
        tonalElevation = 2.dp,
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(
            Modifier.windowInsetsPadding(
                WindowInsets.ime.union(WindowInsets.navigationBars)
                    .only(WindowInsetsSides.Bottom + WindowInsetsSides.Horizontal),
            ),
        ) {
            HorizontalDivider(thickness = 0.5.dp, color = MaterialTheme.colorScheme.outlineVariant)
            Row(
                Modifier.fillMaxWidth().height(48.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Row(
                    Modifier
                        .weight(1f)
                        .horizontalScroll(rememberScrollState())
                        .padding(horizontal = 4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    when {
                        kinds.isNotEmpty() -> {
                            Row(
                                Modifier.padding(horizontal = 4.dp),
                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                kinds.forEachIndexed { index, kind ->
                                    FilterChip(
                                        selected = index == 0,
                                        onClick = {
                                            body.choose(kind.type, kind.props)
                                            if (kind.type == "image") images.pick()
                                        },
                                        label = { Text(kind.label) },
                                        leadingIcon = { Glyph(kind.icon, size = 18.dp) },
                                        modifier = Modifier.height(34.dp),
                                    )
                                }
                            }
                        }
                        selecting -> {
                            Box {
                                IconButton(onClick = { popover = ToolbarPopover.TurnSelection }) {
                                    Glyph(Icon.text, description = "Turn into")
                                }
                                TurnMenu(
                                    open = popover == ToolbarPopover.TurnSelection,
                                    close = { popover = ToolbarPopover.None },
                                ) { kind -> body.turnSelected(kind.type, kind.props) }
                            }
                            IconButton(onClick = { scope.launch { clipboard.setClipEntry(plainClip(body.copy())) } }) {
                                Glyph(Icon.copy, description = "Copy")
                            }
                            IconButton(
                                onClick = {
                                    val cut = body.copy()
                                    body.removeSelected()
                                    scope.launch { clipboard.setClipEntry(plainClip(cut)) }
                                },
                            ) {
                                Glyph(R.drawable.ic_content_cut, description = "Cut")
                            }
                            IconButton(
                                onClick = {
                                    val after = entries.lastOrNull { it.key in selected }?.id
                                    body.clearSelection()
                                    scope.launch {
                                        body.paste(after, clipboard.getClipEntry()?.clipData?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.text?.toString())
                                    }
                                },
                            ) {
                                Glyph(R.drawable.ic_content_paste, description = "Paste after")
                            }
                            IconButton(onClick = body::removeSelected) {
                                Glyph(Icon.trash, description = "Delete blocks")
                            }
                        }
                        block != null -> {
                            Box {
                                IconButton(onClick = { popover = ToolbarPopover.TurnBlock(block.key) }) {
                                    Glyph(Icon.text, description = "Turn into")
                                }
                                TurnMenu(
                                    open = popover == ToolbarPopover.TurnBlock(block.key),
                                    close = { popover = ToolbarPopover.None },
                                ) { kind -> body.set(block.id, kind.type, kind.props) }
                            }
                            IconButton(
                                onClick = {
                                    body.set(
                                        block.id,
                                        if (block.type == "checkListItem") "paragraph" else "checkListItem",
                                        emptyMap(),
                                    )
                                },
                            ) {
                                Glyph(R.drawable.ic_checklist, description = "Checklist")
                            }
                            VerticalDivider(Modifier.height(20.dp).padding(horizontal = 2.dp), color = MaterialTheme.colorScheme.outlineVariant)
                            MarkTools(body, block) { popover = ToolbarPopover.LinkDialog(block.key) }
                            VerticalDivider(Modifier.height(20.dp).padding(horizontal = 2.dp), color = MaterialTheme.colorScheme.outlineVariant)
                            IconButton(onClick = { body.outdent(block.id) }) {
                                Glyph(R.drawable.ic_format_indent_decrease, description = "Outdent")
                            }
                            IconButton(onClick = { body.indent(block.id) }) {
                                Glyph(R.drawable.ic_format_indent_increase, description = "Indent")
                            }
                            if (images.enabled) {
                                IconButton(onClick = images.pick) {
                                    Glyph(Icon.image, description = "Add photo")
                                }
                                IconButton(onClick = images.shoot) {
                                    Glyph(R.drawable.ic_photo_camera, description = "Take photo")
                                }
                            }
                        }
                        else -> {
                            IconButton(onClick = { body.append("checkListItem") }) {
                                Glyph(R.drawable.ic_checklist, description = "Checklist")
                            }
                            if (images.enabled) {
                                IconButton(onClick = images.pick) {
                                    Glyph(Icon.image, description = "Add photo")
                                }
                                IconButton(onClick = images.shoot) {
                                    Glyph(R.drawable.ic_photo_camera, description = "Take photo")
                                }
                            }
                        }
                    }
                }
                VerticalDivider(Modifier.height(24.dp), color = MaterialTheme.colorScheme.outlineVariant)
                IconButton(
                    onClick = {
                        when {
                            kinds.isNotEmpty() -> body.dismissSlash()
                            selecting -> body.clearSelection()
                            else -> focusManager.clearFocus()
                        }
                    },
                ) {
                    Glyph(
                        if (selecting) Icon.check else Icon.keyboard,
                        description = if (selecting) "Done" else "Hide keyboard",
                    )
                }
            }
        }
    }

    val linkTarget = popover as? ToolbarPopover.LinkDialog
    val linkBlock = linkTarget?.let { body.block(it.key) }
    if (linkBlock != null) {
        var address by remember { mutableStateOf("https://") }
        AlertDialog(
            onDismissRequest = { popover = ToolbarPopover.None },
            title = { Text("Link") },
            text = {
                OutlinedTextField(
                    value = address,
                    onValueChange = { address = it },
                    placeholder = { Text("https://") },
                    singleLine = true,
                    shape = MaterialTheme.shapes.medium,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, imeAction = ImeAction.Done),
                    modifier = Modifier.fillMaxWidth(),
                )
            },
            confirmButton = {
                TextButton(
                    onClick = {
                        popover = ToolbarPopover.None
                        body.mark(linkBlock, "link", address.trim().ifEmpty { null })
                    },
                ) {
                    Text("Apply")
                }
            },
            dismissButton = {
                TextButton(onClick = { popover = ToolbarPopover.None }) { Text("Cancel") }
            },
        )
    }
}

@Composable
private fun TurnMenu(open: Boolean, close: () -> Unit, choose: (Kind) -> Unit) {
    DropdownMenu(expanded = open, onDismissRequest = close) {
        for (kind in KINDS.filter { it.type != "divider" && it.type != "image" }) {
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

private class Images(val pick: () -> Unit, val shoot: () -> Unit, val enabled: Boolean)

private const val UNREADABLE = "That image couldn’t be opened."

private class Picked(val bytes: ByteArray, val preview: ImageBitmap, val name: String, val type: String)

private suspend fun picked(context: Context, uri: Uri): Picked? =
    withContext(Dispatchers.IO) {
        runCatching {
            val resolver = context.contentResolver
            val bytes = resolver.openInputStream(uri)?.use { it.readBytes() } ?: return@runCatching null
            val name = resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { cursor ->
                if (cursor.moveToFirst()) cursor.getString(0) else null
            } ?: "Image.jpg"
            val preview = ImageDecoder.decodeBitmap(ImageDecoder.createSource(ByteBuffer.wrap(bytes))) { decoder, info, _ ->
                val width = info.size.width
                if (width > 1440) decoder.setTargetSize(1440, info.size.height * 1440 / width)
                decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
            }
            Picked(bytes, preview.asImageBitmap(), name, resolver.getType(uri) ?: "image/jpeg")
        }.getOrNull()
    }

private fun camera(context: Context): Uri {
    val file = File(context.cacheDir, "camera").apply { mkdirs() }.resolve("photo.jpg")
    return FileProvider.getUriForFile(context, "${context.packageName}.files", file)
}

private data class Lift(val from: Int, val size: Int, val above: Int)

private val STAMP = SimpleDateFormat("MMM d, h.mm.ss a", Locale.getDefault())
private val TIME = SimpleDateFormat("MMM d, h:mm a", Locale.getDefault())

@Composable
private fun MarkTools(body: Body, block: Body.Block, link: () -> Unit) {
    val row by block.rowState.collectAsStateWithLifecycle()
    val marked by remember(body, block, row) {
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
        ) {
            Glyph(icon, size = 20.dp, description = label)
        }
    }
    IconButton(onClick = link, enabled = marked != null) {
        Glyph(Icon.link, size = 20.dp, description = "Link")
    }
}

private val MARKS = listOf(
    Triple("bold", R.drawable.ic_format_bold, "Bold"),
    Triple("italic", R.drawable.ic_format_italic, "Italic"),
    Triple("underline", R.drawable.ic_format_underlined, "Underline"),
    Triple("strike", R.drawable.ic_format_strikethrough, "Strikethrough"),
    Triple("code", R.drawable.ic_code, "Code"),
)

private val EMOJI = listOf("📄", "📝", "📌", "📚", "🗂️", "🧭", "🚀", "💡", "✅", "🎯", "🛠️", "🔒", "🌱", "🍳", "✈️", "🎨", "📈", "🧪")
