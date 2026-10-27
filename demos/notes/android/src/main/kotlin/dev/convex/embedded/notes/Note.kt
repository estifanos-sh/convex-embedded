package dev.convex.embedded.notes

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.Crossfade
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.Undo
import androidx.compose.material.icons.filled.Block
import androidx.compose.material.icons.filled.Bookmark
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Favorite
import androidx.compose.material.icons.filled.History
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.outlined.Save
import androidx.compose.material.icons.outlined.Verified
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CenterAlignedTopAppBar
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.doubleOrNull

/**
 * One document: its title and body edited in place, its likes, tags and review status, and its
 * revisions; loading until the device holds the row and every block of the body.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun NoteScreen(note: NoteModel, app: AppModel) {
    val scope = rememberCoroutineScope()
    var deleting by remember { mutableStateOf(false) }
    var menu by remember { mutableStateOf(false) }
    Scaffold(
        containerColor = Theme.surface,
        topBar = {
            CenterAlignedTopAppBar(
                navigationIcon = {
                    IconButton(onClick = app::back) {
                        Icon(Icons.AutoMirrored.Filled.ArrowBack, contentDescription = "Back", tint = Theme.primary)
                    }
                },
                title = {
                    StatusPill(app.connection.link, note.saving, note.saveFailure) {
                        note.title.retry()
                        note.body.retry()
                    }
                },
                actions = {
                    IconButton(onClick = { note.revisionsShown = true }, enabled = note.loaded) {
                        Icon(Icons.Default.History, contentDescription = "Revisions", tint = Theme.primary)
                    }
                    Box {
                        IconButton(onClick = { menu = true }, enabled = note.read.value?.isNotEmpty() == true) {
                            Icon(Icons.Default.MoreVert, contentDescription = "More", tint = Theme.primary)
                        }
                        DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                            DropdownMenuItem(
                                text = { Text("Delete Document") },
                                leadingIcon = { Icon(Icons.Default.Delete, contentDescription = null) },
                                onClick = {
                                    menu = false
                                    deleting = true
                                },
                            )
                        }
                    }
                },
                colors = TopAppBarDefaults.topAppBarColors(containerColor = Theme.surface),
            )
        },
    ) { padding ->
        val state = when {
            note.unavailable != null -> 0
            note.loaded -> 1
            else -> 2
        }
        Crossfade(state, Modifier.padding(padding), label = "note") { shown ->
            when (shown) {
                0 -> Placeholder("Document unavailable", note.unavailable.orEmpty(), error = true, action = "Open again" to note::reopen)
                1 -> Editor(note, app)
                else -> Column(
                    Modifier.fillMaxSize(),
                    verticalArrangement = Arrangement.Center,
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    CircularProgressIndicator(color = Theme.accent)
                    Spacer(Modifier.height(12.dp))
                    Text("Opening", fontSize = 15.sp, color = Theme.secondary)
                }
            }
        }
    }
    if (deleting) {
        val title = note.title.draft.ifEmpty { "Untitled" }
        AlertDialog(
            onDismissRequest = { deleting = false },
            title = { Text("Delete this document?") },
            text = { Text("“$title” will be removed from every device.") },
            confirmButton = {
                TextButton(onClick = {
                    deleting = false
                    scope.launch { app.delete(note.id) }
                }) { Text("Delete Document", color = Theme.errorText) }
            },
            dismissButton = { TextButton(onClick = { deleting = false }) { Text("Cancel") } },
            containerColor = Theme.raised,
        )
    }
    if (note.revisionsShown) RevisionsSheet(note)
}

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

@Composable
private fun Editor(note: NoteModel, app: AppModel) {
    val body = remember { FocusRequester() }
    val text = TextStyle(color = Theme.primary)
    Column(Modifier.fillMaxSize().imePadding()) {
        val (title, titled) = follow(note.title.draft)
        BasicTextField(
            value = title,
            onValueChange = { note.type(titled(it).text) },
            textStyle = text.copy(fontSize = 28.sp, fontWeight = FontWeight.Bold),
            cursorBrush = SolidColor(Theme.primary),
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Next),
            keyboardActions = KeyboardActions(onNext = { body.requestFocus() }),
            decorationBox = { inner ->
                Box {
                    if (title.text.isEmpty()) Text("Untitled", fontSize = 28.sp, fontWeight = FontWeight.Bold, color = Theme.tertiary)
                    inner()
                }
            },
            modifier = Modifier.fillMaxWidth().padding(horizontal = 20.dp).padding(top = 8.dp)
                .semantics { contentDescription = "Document title" },
        )
        MetaBar(note, Modifier.padding(horizontal = 20.dp, vertical = 12.dp))
        (note.saveFailure ?: note.failure)?.let { failure ->
            Banner(failure, Modifier.padding(horizontal = 16.dp).padding(bottom = 8.dp)) { note.failure = null }
        }
        HorizontalDivider(color = Theme.border)
        val (shown, edited) = follow(note.body.text)
        BasicTextField(
            value = shown,
            onValueChange = { note.body.edit(edited(it).text) },
            textStyle = text.copy(fontSize = 17.sp, lineHeight = 26.sp),
            cursorBrush = SolidColor(Theme.primary),
            decorationBox = { inner ->
                Box {
                    if (shown.text.isEmpty()) Text("Start writing…", fontSize = 17.sp, color = Theme.tertiary)
                    inner()
                }
            },
            modifier = Modifier.weight(1f).fillMaxWidth().padding(horizontal = 20.dp, vertical = 8.dp)
                .focusRequester(body)
                .semantics { contentDescription = "Document body" },
        )
        Column(Modifier.padding(horizontal = 20.dp, vertical = 8.dp)) {
            if (note.body.hidden > 0) {
                Text(
                    "${note.body.hidden} more blocks (images, tables, nested lists) open on the web",
                    fontSize = 12.sp,
                    color = Theme.tertiary,
                )
                Spacer(Modifier.height(4.dp))
            }
            PerfReadout(app.perf, listOf(Perf.Kind.Open, Perf.Kind.Keystroke))
        }
    }
}

/**
 * Likes, tags and review status. Likes and tags are collaborative values written as plain ones,
 * so every device's likes add up and tags merge.
 */
@Composable
private fun MetaBar(note: NoteModel, modifier: Modifier) {
    val scope = rememberCoroutineScope()
    val focus = LocalFocusManager.current
    var tag by remember { mutableStateOf("") }
    val meta = note.meta.value
    Row(
        modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Row(
            Modifier
                .height(30.dp)
                .background(Theme.raised, CircleShape)
                .clickable(enabled = meta != null) { scope.launch { note.like() } }
                .padding(horizontal = 10.dp)
                .semantics { contentDescription = "Like document" },
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(Icons.Default.Favorite, contentDescription = null, tint = Theme.primary, modifier = Modifier.size(14.dp))
            Spacer(Modifier.size(4.dp))
            Text(meta?.let { "${it.likes.toInt()}" } ?: "–", fontSize = 13.sp, fontWeight = FontWeight.SemiBold, color = Theme.primary)
        }
        AnimatedVisibility(note.review.value != null) {
            val review = note.review.value
            Row(
                Modifier
                    .height(30.dp)
                    .border(1.dp, Theme.border, CircleShape)
                    .padding(horizontal = 10.dp)
                    .semantics { contentDescription = "Review status ${review?.status}" },
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(Icons.Outlined.Verified, contentDescription = null, tint = Theme.secondary, modifier = Modifier.size(14.dp))
                Spacer(Modifier.size(4.dp))
                Text(review?.status.orEmpty().replaceFirstChar { it.uppercase() }, fontSize = 13.sp, color = Theme.secondary)
            }
        }
        meta?.tags.orEmpty().forEach { held ->
            Row(
                Modifier.height(30.dp).background(Theme.background, CircleShape).padding(horizontal = 10.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text("#$held", fontSize = 13.sp, color = Theme.secondary)
                Spacer(Modifier.size(4.dp))
                Icon(
                    Icons.Default.Close,
                    contentDescription = "Remove tag $held",
                    tint = Theme.secondary,
                    modifier = Modifier.size(12.dp).clickable { scope.launch { note.tag(held, present = false) } },
                )
            }
        }
        BasicTextField(
            value = tag,
            onValueChange = { tag = it },
            enabled = meta != null,
            singleLine = true,
            textStyle = TextStyle(color = Theme.primary, fontSize = 13.sp),
            cursorBrush = SolidColor(Theme.primary),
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
                    if (tag.isEmpty()) Text("Add tag", fontSize = 13.sp, color = Theme.tertiary)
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
@OptIn(ExperimentalMaterial3Api::class)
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
    ModalBottomSheet(onDismissRequest = dismiss, sheetState = sheet, containerColor = Theme.background) {
        val open = selected
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (open == null) {
                TextButton(onClick = dismiss) { Text("Done", color = Theme.primary) }
            } else {
                IconButton(onClick = { selected = null }) {
                    Icon(Icons.AutoMirrored.Filled.ArrowBack, contentDescription = "Back", tint = Theme.primary)
                }
            }
            Text(
                open?.let { origin(it.origin) } ?: "Revisions",
                fontWeight = FontWeight.SemiBold,
                color = Theme.primary,
                modifier = Modifier.weight(1f),
            )
            if (open == null) {
                IconButton(enabled = !busy, onClick = {
                    scope.launch {
                        busy = true
                        note.savepoint()
                        busy = false
                    }
                }) { Icon(Icons.Outlined.Save, contentDescription = "Savepoint", tint = Theme.primary) }
            } else {
                IconButton(enabled = !busy, onClick = {
                    scope.launch {
                        busy = true
                        note.restore(open.revId)
                        busy = false
                        if (note.failure == null) selected = null
                    }
                }) { Icon(Icons.AutoMirrored.Filled.Undo, contentDescription = "Restore", tint = Theme.primary) }
            }
        }
        Box(Modifier.fillMaxWidth().height(480.dp)) {
            if (open != null) {
                RevisionDetail(note, open)
            } else {
                when (val state = note.revisions?.state ?: Live.State.Loading) {
                    Live.State.Loading -> Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                        CircularProgressIndicator(color = Theme.accent)
                    }
                    is Live.State.Failed -> Placeholder("Couldn’t read revisions", state.message, error = true)
                    is Live.State.Ready -> RevisionList(
                        state.value.page.filter { it.status == "retained" }.sortedByDescending { it.createdAt },
                    ) { selected = it }
                }
            }
        }
    }
}

@Composable
private fun RevisionList(revisions: List<NoteModel.Revision>, open: (NoteModel.Revision) -> Unit) {
    if (revisions.isEmpty()) {
        Placeholder(
            "No revisions yet",
            "A write the app refused is kept here instead of being lost. Take a savepoint to come back to.",
        )
        return
    }
    LazyColumn(Modifier.fillMaxSize().padding(horizontal = 12.dp)) {
        for ((kind, title) in SECTIONS) {
            val entries = revisions.filter { section(it.origin) == kind }
            if (entries.isEmpty()) continue
            item(key = kind) {
                Text(title.uppercase(), fontSize = 12.sp, color = Theme.tertiary, modifier = Modifier.padding(start = 8.dp, top = 16.dp, bottom = 6.dp))
            }
            items(entries, key = { it.revId }) { revision ->
                Row(
                    Modifier
                        .fillMaxWidth()
                        .padding(vertical = 2.dp)
                        .background(Theme.surface, RoundedCornerShape(10.dp))
                        .clickable { open(revision) }
                        .padding(12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(
                        if (revision.origin == "rejected") Icons.Default.Block else Icons.Default.Bookmark,
                        contentDescription = null,
                        tint = Theme.secondary,
                    )
                    Spacer(Modifier.size(12.dp))
                    Column {
                        Text(origin(revision.origin), fontSize = 15.sp, fontWeight = FontWeight.SemiBold, color = Theme.primary)
                        Text(TIME.format(Date(revision.createdAt.toLong())), fontSize = 12.sp, color = Theme.tertiary)
                    }
                }
            }
        }
    }
}

@Composable
private fun RevisionDetail(note: NoteModel, revision: NoteModel.Revision) {
    Column(Modifier.fillMaxSize().padding(horizontal = 20.dp)) {
        Text(
            (if (revision.deleted) "A deletion" else "What this revision holds").uppercase(),
            fontSize = 12.sp,
            color = Theme.tertiary,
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
        Text(label, fontSize = 15.sp, color = Theme.primary, modifier = Modifier.weight(1f))
        Text(value, fontSize = 15.sp, color = Theme.secondary)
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
