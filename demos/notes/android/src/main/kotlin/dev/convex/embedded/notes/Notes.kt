package dev.convex.embedded.notes

import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.Crossfade
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.Article
import androidx.compose.material.icons.automirrored.outlined.KeyboardArrowRight
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.PushPin
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Star
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material.icons.outlined.Cloud
import androidx.compose.material.icons.outlined.CloudDone
import androidx.compose.material.icons.outlined.CloudOff
import androidx.compose.material.icons.outlined.CloudUpload
import androidx.compose.material.icons.outlined.EditNote
import androidx.compose.material.icons.outlined.StarOutline
import androidx.compose.material.icons.outlined.SyncProblem
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FloatingActionButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LargeTopAppBar
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SwipeToDismissBox
import androidx.compose.material3.SwipeToDismissBoxValue
import androidx.compose.material3.Text
import androidx.compose.material3.TextField
import androidx.compose.material3.TextFieldDefaults
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.rememberSwipeToDismissBoxState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import kotlinx.coroutines.launch

/** The app: the documents list, and the note on top of the navigation stack over it. */
@Composable
fun NotesScreen(app: AppModel) {
    MaterialTheme(
        colorScheme = darkColorScheme(
            primary = Theme.primary,
            background = Theme.background,
            surface = Theme.background,
            onSurface = Theme.primary,
            onBackground = Theme.primary,
            surfaceContainerLow = Theme.surface,
            surfaceContainer = Theme.surface,
            surfaceContainerHigh = Theme.raised,
        ),
    ) {
        val top = app.path.lastOrNull()
        BackHandler(enabled = top != null) { app.back() }
        // The note is keyed by its id, so a note leaving the stack is never opened again to draw
        // its exit.
        if (top == null) DocumentsScreen(app) else androidx.compose.runtime.key(top) { NoteScreen(app.note(top), app) }
    }
}

/**
 * The documents list: the pinned documents, then every document a page at a time, newest first;
 * a search of the titles; a button that creates a document and opens it.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun DocumentsScreen(app: AppModel) {
    val scope = rememberCoroutineScope()
    val scroll = TopAppBarDefaults.exitUntilCollapsedScrollBehavior()
    Scaffold(
        modifier = Modifier.nestedScroll(scroll.nestedScrollConnection),
        containerColor = Theme.background,
        topBar = {
            LargeTopAppBar(
                title = { Text("Notes", fontWeight = FontWeight.Bold) },
                actions = {
                    StatusPill(app.connection.link, saving = false, failure = null)
                    Spacer(Modifier.size(12.dp))
                },
                colors = TopAppBarDefaults.topAppBarColors(
                    containerColor = Theme.background,
                    scrolledContainerColor = Theme.background,
                    titleContentColor = Theme.primary,
                ),
                scrollBehavior = scroll,
            )
        },
        floatingActionButton = {
            FloatingActionButton(
                onClick = { scope.launch { app.create() } },
                containerColor = Theme.accent,
                contentColor = Color.White,
                modifier = Modifier.semantics { contentDescription = "Create document" },
            ) {
                if (app.creating) {
                    CircularProgressIndicator(Modifier.size(22.dp), color = Color.White, strokeWidth = 2.dp)
                } else {
                    Icon(Icons.Outlined.EditNote, contentDescription = null)
                }
            }
        },
    ) { padding ->
        Column(Modifier.padding(padding).fillMaxSize()) {
            SearchField(app.search, app::searchChanged)
            val pages = app.found ?: app.list
            val shown = when {
                pages.status == Pages.Status.LoadingFirstPage -> if (pages.failure == null) Shown.Loading else Shown.Failed
                app.rows.isEmpty() -> Shown.Empty
                else -> Shown.Rows
            }
            // The list stays in place under every state, so the title it scrolls never leaves and
            // returns when the first answer lands.
            Box(Modifier.fillMaxSize()) {
                DocumentList(app, pages)
                Crossfade(shown, label = "documents") { state ->
                    when (state) {
                        Shown.Loading -> Column(
                            Modifier.fillMaxSize(),
                            verticalArrangement = Arrangement.Center,
                            horizontalAlignment = Alignment.CenterHorizontally,
                        ) {
                            CircularProgressIndicator(color = Theme.accent)
                            Spacer(Modifier.height(12.dp))
                            Text("Opening the embedded store…", fontSize = 15.sp, color = Theme.secondary)
                        }
                        Shown.Failed -> Placeholder("Couldn’t open documents", pages.failure.orEmpty(), error = true)
                        Shown.Empty ->
                            if (app.found != null) {
                                Placeholder("No matching documents", "Try a different title.")
                            } else {
                                Placeholder(
                                    "Your workspace is ready",
                                    "Create a document. Changes are stored instantly and remain available offline.",
                                    action = "Create document" to { scope.launch { app.create() } },
                                )
                            }
                        Shown.Rows -> {}
                    }
                }
            }
        }
    }
}

private enum class Shown { Loading, Failed, Empty, Rows }

@Composable
private fun SearchField(search: String, changed: (String) -> Unit) {
    TextField(
        value = search,
        onValueChange = changed,
        placeholder = { Text("Search documents") },
        leadingIcon = { Icon(Icons.Default.Search, contentDescription = null) },
        trailingIcon = {
            if (search.isNotEmpty()) {
                IconButton(onClick = { changed("") }) { Icon(Icons.Default.Close, contentDescription = "Clear search") }
            }
        },
        singleLine = true,
        shape = RoundedCornerShape(10.dp),
        colors = TextFieldDefaults.colors(
            focusedContainerColor = Theme.surface,
            unfocusedContainerColor = Theme.surface,
            focusedIndicatorColor = Color.Transparent,
            unfocusedIndicatorColor = Color.Transparent,
            focusedTextColor = Theme.primary,
            unfocusedTextColor = Theme.primary,
            focusedPlaceholderColor = Theme.tertiary,
            unfocusedPlaceholderColor = Theme.tertiary,
            focusedLeadingIconColor = Theme.tertiary,
            unfocusedLeadingIconColor = Theme.tertiary,
            cursorColor = Theme.primary,
        ),
        modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 4.dp),
    )
}

@Composable
private fun DocumentList(app: AppModel, pages: Pages<Summary>) {
    val scope = rememberCoroutineScope()
    val pinned = app.pinnedIds
    val rows = app.rows
    LazyColumn(contentPadding = PaddingValues(bottom = 88.dp)) {
        app.failure?.let { failure ->
            item { Banner(failure, Modifier.padding(horizontal = 12.dp, vertical = 4.dp)) { app.failure = null } }
        }
        item {
            PerfReadout(app.perf, listOf(Perf.Kind.List, Perf.Kind.Search, Perf.Kind.Update), Modifier.padding(horizontal = 16.dp))
        }
        if (pinned.isNotEmpty() && app.found == null) {
            item {
                Row(Modifier.padding(horizontal = 16.dp, vertical = 6.dp), verticalAlignment = Alignment.CenterVertically) {
                    Icon(Icons.Default.PushPin, contentDescription = null, tint = Theme.tertiary, modifier = Modifier.size(14.dp))
                    Spacer(Modifier.size(6.dp))
                    Text("${pinned.size} pinned on this device", fontSize = 12.sp, color = Theme.tertiary)
                }
            }
        }
        itemsIndexed(rows, key = { _, document -> document.id }) { index, document ->
            val held = document.id in pinned
            SwipeRow(
                pinned = held,
                delete = { scope.launch { app.delete(document.id) } },
                pin = { scope.launch { app.togglePin(document.id) } },
            ) {
                DocumentRow(document, held, open = { app.open(document.id) }, pin = { scope.launch { app.togglePin(document.id) } })
            }
            if (index == rows.lastIndex) LaunchedEffect(document.id) { pages.loadMore() }
        }
        if (pages.status == Pages.Status.LoadingMore) {
            item {
                Box(Modifier.fillMaxWidth().padding(12.dp), contentAlignment = Alignment.Center) {
                    CircularProgressIndicator(color = Theme.accent, modifier = Modifier.size(24.dp))
                }
            }
        }
    }
}

/** A row's swipes: toward the start deletes the document, toward the end pins or unpins it. */
@Composable
private fun SwipeRow(pinned: Boolean, delete: () -> Unit, pin: () -> Unit, content: @Composable () -> Unit) {
    val scope = rememberCoroutineScope()
    val state = rememberSwipeToDismissBoxState()
    SwipeToDismissBox(
        state = state,
        modifier = Modifier.padding(horizontal = 12.dp, vertical = 4.dp),
        onDismiss = { value ->
            if (value == SwipeToDismissBoxValue.EndToStart) delete() else pin()
            scope.launch { state.reset() }
        },
        backgroundContent = {
            val toStart = state.dismissDirection == SwipeToDismissBoxValue.EndToStart
            Box(
                Modifier.fillMaxSize().background(
                    if (toStart) Color(0xffb3261e) else Theme.accent,
                    RoundedCornerShape(10.dp),
                ).padding(horizontal = 20.dp),
                contentAlignment = if (toStart) Alignment.CenterEnd else Alignment.CenterStart,
            ) {
                if (toStart) {
                    Icon(Icons.Default.Delete, contentDescription = "Delete", tint = Color.White)
                } else {
                    Text(if (pinned) "Unpin" else "Pin", color = Color.White, fontWeight = FontWeight.SemiBold)
                }
            }
        },
    ) { content() }
}

@Composable
private fun DocumentRow(document: Summary, pinned: Boolean, open: () -> Unit, pin: () -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .heightIn(min = 62.dp)
            .background(Theme.surface, RoundedCornerShape(10.dp))
            .border(BorderStroke(1.dp, Theme.border), RoundedCornerShape(10.dp))
            .clickable(onClickLabel = "Opens this document", onClick = open)
            .padding(horizontal = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(Icons.AutoMirrored.Outlined.Article, contentDescription = null, tint = Theme.tertiary)
        Spacer(Modifier.size(12.dp))
        Column(Modifier.weight(1f)) {
            Text(
                document.title.ifEmpty { "Untitled" },
                fontSize = 15.sp,
                fontWeight = FontWeight.SemiBold,
                color = Theme.primary,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Spacer(Modifier.height(4.dp))
            Text(UPDATED.format(Date(document.updatedAt.toLong())), fontSize = 12.sp, color = Theme.tertiary)
        }
        IconButton(onClick = pin) {
            Icon(
                if (pinned) Icons.Default.Star else Icons.Outlined.StarOutline,
                contentDescription = if (pinned) "Unpin document" else "Pin document",
                tint = if (pinned) Theme.primary else Theme.tertiary,
            )
        }
        Icon(Icons.AutoMirrored.Outlined.KeyboardArrowRight, contentDescription = null, tint = Theme.tertiary)
    }
}

private val UPDATED = SimpleDateFormat("MMM d, h:mm a", Locale.getDefault())

/**
 * Where the document's writes and the device's link to the deployment stand, as the Expo demo
 * tells it (`demos/notes/native/src/status.ts`).
 */
@Composable
fun StatusPill(link: Connection.Link, saving: Boolean, failure: String?, retry: (() -> Unit)? = null) {
    val target = when {
        failure != null -> Phase.Retry
        saving -> Phase.Saving
        link == Connection.Link.Online -> Phase.Synced
        link == Connection.Link.Offline -> Phase.Offline
        else -> Phase.Connecting
    }
    var shown by remember { mutableStateOf(target) }
    // A phase that holds for less than two frames never reaches the screen.
    LaunchedEffect(target) {
        withFrameNanos {}
        withFrameNanos {}
        shown = target
    }
    Box(
        Modifier
            .background(Theme.surface, CircleShape)
            .border(BorderStroke(1.dp, Theme.border), CircleShape)
            .clickable(enabled = failure != null) { retry?.invoke() }
            .heightIn(min = 30.dp)
            .padding(horizontal = 12.dp)
            .semantics { contentDescription = failure?.let { "${shown.label}: $it" } ?: shown.label },
        contentAlignment = Alignment.Center,
    ) {
        // Every phase laid out unseen keeps the pill as wide as its widest label, so a change of
        // phase never moves the bar around it.
        Phase.entries.forEach { PhaseContent(it, Modifier.alpha(0f).clearAndSetSemantics {}, pulsing = false) }
        AnimatedContent(shown, transitionSpec = { fadeIn(tween(350)) togetherWith fadeOut(tween(350)) }, label = "phase") {
            PhaseContent(it)
        }
    }
}

enum class Phase(val label: String, val icon: ImageVector, val tone: Color) {
    Connecting("Connecting", Icons.Outlined.Cloud, Theme.progress),
    Synced("Synced", Icons.Outlined.CloudDone, Theme.success),
    Offline("Saved offline", Icons.Outlined.CloudOff, Theme.warning),
    Saving("Saving", Icons.Outlined.CloudUpload, Theme.progress),
    Retry("Retry", Icons.Outlined.SyncProblem, Theme.errorText),
}

@Composable
private fun PhaseContent(phase: Phase, modifier: Modifier = Modifier, pulsing: Boolean = true) {
    val pulse = if (pulsing && phase == Phase.Connecting) {
        rememberInfiniteTransition(label = "pulse")
            .animateFloat(1f, 0.35f, infiniteRepeatable(tween(800), RepeatMode.Reverse), label = "pulse").value
    } else {
        1f
    }
    Row(modifier.padding(vertical = 5.dp), verticalAlignment = Alignment.CenterVertically) {
        Icon(phase.icon, contentDescription = null, tint = phase.tone, modifier = Modifier.size(16.dp).alpha(pulse))
        Spacer(Modifier.size(5.dp))
        Text(phase.label, fontSize = 13.sp, fontWeight = FontWeight.SemiBold, color = Theme.secondary)
    }
}

@Composable
fun Banner(message: String, modifier: Modifier = Modifier, dismiss: () -> Unit) {
    Row(
        modifier.fillMaxWidth().background(Theme.errorBackground, RoundedCornerShape(8.dp)).padding(12.dp),
        verticalAlignment = Alignment.Top,
    ) {
        Icon(Icons.Default.Warning, contentDescription = null, tint = Theme.errorText, modifier = Modifier.size(16.dp))
        Spacer(Modifier.size(8.dp))
        SelectionContainer(Modifier.weight(1f)) { Text(message, fontSize = 13.sp, color = Theme.errorText) }
        Icon(
            Icons.Default.Close,
            contentDescription = "Dismiss",
            tint = Theme.errorText,
            modifier = Modifier.size(18.dp).clickable(onClick = dismiss),
        )
    }
}

@Composable
fun Placeholder(title: String, message: String, error: Boolean = false, action: Pair<String, () -> Unit>? = null) {
    Box(Modifier.fillMaxSize().padding(24.dp), contentAlignment = Alignment.Center) {
        Column(Modifier.widthIn(max = 340.dp), horizontalAlignment = Alignment.CenterHorizontally) {
            Text(title, fontSize = 18.sp, fontWeight = FontWeight.Bold, color = Theme.primary, textAlign = TextAlign.Center)
            Spacer(Modifier.height(12.dp))
            SelectionContainer {
                Text(message, fontSize = 15.sp, color = if (error) Theme.errorText else Theme.secondary, textAlign = TextAlign.Center)
            }
            action?.let { (label, run) ->
                Spacer(Modifier.height(20.dp))
                Box(
                    Modifier
                        .heightIn(min = 46.dp)
                        .background(Theme.accent, RoundedCornerShape(8.dp))
                        .clickable(onClick = run)
                        .padding(horizontal = 20.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(label, fontSize = 15.sp, fontWeight = FontWeight.Bold, color = Color.White)
                }
            }
        }
    }
}

/** The local store's latencies: for each kind, the last span measured and the median so far. */
@Composable
fun PerfReadout(perf: Perf, kinds: List<Perf.Kind>, modifier: Modifier = Modifier) {
    val shown = kinds.mapNotNull { kind ->
        val last = perf.last(kind) ?: return@mapNotNull null
        val median = perf.percentile(kind, 0.5) ?: return@mapNotNull null
        "${kind.label} ${ms(last)} (p50 ${ms(median)})"
    }
    Text(
        shown.joinToString("  ·  "),
        fontSize = 11.sp,
        fontFamily = FontFamily.Monospace,
        color = Theme.success.copy(alpha = 0.8f),
        minLines = 2,
        maxLines = 2,
        modifier = modifier.fillMaxWidth().semantics { contentDescription = "Local store latency" },
    )
}

private fun ms(value: Double): String = if (value < 10) "%.1f ms".format(value) else "%.0f ms".format(value)

