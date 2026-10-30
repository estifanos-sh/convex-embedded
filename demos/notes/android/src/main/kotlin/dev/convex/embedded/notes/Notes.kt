package dev.convex.embedded.notes

import androidx.activity.compose.BackHandler
import androidx.activity.compose.PredictiveBackHandler
import androidx.annotation.DrawableRes
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.Crossfade
import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.input.clearText
import androidx.compose.foundation.text.input.rememberTextFieldState
import androidx.compose.foundation.text.input.setTextAndPlaceCursorAtEnd
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.IconToggleButton
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.LoadingIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.FloatingActionButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SearchBar
import androidx.compose.material3.SearchBarDefaults
import androidx.compose.material3.SegmentedListItem
import androidx.compose.material3.Surface
import androidx.compose.material3.SwipeToDismissBox
import androidx.compose.material3.SwipeToDismissBoxValue
import androidx.compose.material3.Text
import androidx.compose.material3.adaptive.ExperimentalMaterial3AdaptiveApi
import androidx.compose.material3.adaptive.currentWindowAdaptiveInfo
import androidx.compose.material3.adaptive.layout.AnimatedPane
import androidx.compose.material3.adaptive.layout.ListDetailPaneScaffold
import androidx.compose.material3.adaptive.layout.ListDetailPaneScaffoldDefaults
import androidx.compose.material3.adaptive.layout.ListDetailPaneScaffoldRole
import androidx.compose.material3.adaptive.layout.MutableThreePaneScaffoldState
import androidx.compose.material3.adaptive.layout.PaneScaffoldDirective
import androidx.compose.material3.adaptive.layout.ThreePaneScaffoldDestinationItem
import androidx.compose.material3.adaptive.layout.calculatePaneScaffoldDirective
import androidx.compose.material3.adaptive.layout.calculateThreePaneScaffoldValue
import androidx.compose.material3.rememberSearchBarState
import androidx.compose.material3.rememberSwipeToDismissBoxState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/**
 * The app: the documents list and the note on top of the navigation stack, side by side where the
 * window is wide enough for two panes, else the note over the list.
 */
@OptIn(ExperimentalMaterial3AdaptiveApi::class)
@Composable
fun NotesScreen(app: AppModel) {
    NotesTheme {
        val top = app.path.lastOrNull()
        // Focusing the shown pane would focus the list's search field at launch, and a focused
        // search bar expands over the list with the keyboard up.
        val directive = calculatePaneScaffoldDirective(currentWindowAdaptiveInfo()).let {
            PaneScaffoldDirective(
                it.maxHorizontalPartitions,
                it.horizontalPartitionSpacerSize,
                it.maxVerticalPartitions,
                it.verticalPartitionSpacerSize,
                it.defaultPanePreferredWidth,
                it.defaultPanePreferredHeight,
                it.excludedBounds,
                shouldAutoFocusCurrentDestination = false,
            )
        }
        val strategies = ListDetailPaneScaffoldDefaults.adaptStrategies()
        val panes = { id: String? ->
            val role = if (id == null) ListDetailPaneScaffoldRole.List else ListDetailPaneScaffoldRole.Detail
            calculateThreePaneScaffoldValue(directive.maxHorizontalPartitions, strategies, ThreePaneScaffoldDestinationItem(role, id))
        }
        val shown = panes(top)
        val scaffold = remember { MutableThreePaneScaffoldState(shown) }
        // Follows the stack from the change itself rather than from the composition that read it,
        // so a note pushed once its reads settle heads for its pane in that same frame, not the
        // next one.
        val target by rememberUpdatedState(panes)
        LaunchedEffect(scaffold) {
            snapshotFlow { target(app.path.lastOrNull()) }.collectLatest { scaffold.animateTo(it) }
        }
        // The navigation stack is the model's, which launch drills push to as well, so the
        // scaffold follows it, and the back gesture seeks toward the pane under the top one as
        // `ThreePaneScaffoldPredictiveBackHandler` does for a navigator of its own.
        PredictiveBackHandler(enabled = top != null) { events ->
            val under = panes(app.path.getOrNull(app.path.lastIndex - 1))
            try {
                events.collect { event ->
                    scaffold.seekTo(BACK_EASING.transform(event.progress) * BACK_RATIO, under, isPredictiveBackInProgress = true)
                }
                app.back()
            } catch (cancelled: CancellationException) {
                withContext(NonCancellable) { scaffold.animateTo(shown) }
                throw cancelled
            }
        }
        BackHandler(enabled = app.opening != null) { app.cancel() }
        val single = directive.maxHorizontalPartitions == 1
        ListDetailPaneScaffold(
            directive = directive,
            scaffoldState = scaffold,
            listPane = {
                AnimatedPane {
                    DocumentsScreen(app, selected = top.takeUnless { single }) { id ->
                        if (single || id != top) app.tap(id, replace = !single)
                    }
                }
            },
            detailPane = {
                AnimatedPane {
                    if (top == null) {
                        Placeholder("Pick a document", "Its title and body open here, editable offline.")
                    } else {
                        // Keyed by its id, so a note leaving the stack is never opened again to
                        // draw its exit.
                        key(top) { NoteScreen(app.note(top), app, inPane = !single) }
                    }
                }
            },
        )
    }
}

private val BACK_EASING = CubicBezierEasing(0.1f, 0.1f, 0f, 1f)
private const val BACK_RATIO = 0.1f

/**
 * The documents list: the pinned documents, then every document a page at a time, newest first;
 * a search of the titles; a button that creates a document and opens it.
 */
@OptIn(ExperimentalMaterial3Api::class, ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun DocumentsScreen(app: AppModel, selected: String?, open: (String) -> Unit) {
    val scope = rememberCoroutineScope()
    val list = rememberLazyListState()
    // Segmented list items are surface-colored and stand out on a container, as Material 3
    // Expressive lays them out.
    val container = MaterialTheme.colorScheme.surfaceContainer
    Scaffold(
        containerColor = container,
        floatingActionButton = {
            FloatingActionButton(
                onClick = { scope.launch { app.create() } },
                modifier = Modifier.semantics { contentDescription = "Create document" },
            ) {
                if (app.creating) {
                    LoadingIndicator(Modifier.size(24.dp), color = MaterialTheme.colorScheme.onPrimaryContainer)
                } else {
                    Icon(painterResource(R.drawable.ic_add), contentDescription = null)
                }
            }
        },
    ) { padding ->
        // Edge to edge: the list scrolls under the navigation bar, padded clear of it at its end.
        Column(Modifier.padding(top = padding.calculateTopPadding()).statusBarsPadding().fillMaxSize()) {
            Search(app)
            val pages = app.found ?: app.list
            val shown = when {
                pages.status == Pages.Status.LoadingFirstPage -> if (pages.failure == null) Shown.Loading else Shown.Failed
                app.rows.isEmpty() -> Shown.Empty
                else -> Shown.Rows
            }
            // The list stays in place under every state, so the title it scrolls never leaves and
            // returns when the first answer lands.
            Box(Modifier.fillMaxSize()) {
                DocumentList(app, pages, selected, open, list)
                Crossfade(shown, label = "documents") { state ->
                    when (state) {
                        // Words alone, no indicator: a held store answers a frame or two after
                        // launch, so this is drawn in the first frame, whose draw the list's answer
                        // waits behind. The indicator's morphing shape adds three GPU programs to
                        // compile to that frame where no shader cache persists (the emulator).
                        Shown.Loading ->
                            Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                                Text(
                                    "Opening the embedded store…",
                                    style = MaterialTheme.typography.bodyLarge,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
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

/** The title search: a bar over the list, which shows what its words found as they are typed. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun Search(app: AppModel) {
    val focus = LocalFocusManager.current
    val bar = rememberSearchBarState()
    val words = rememberTextFieldState(app.search)
    // The words the field last gave the model: a search the model holds that differs from them
    // came from elsewhere (a launch drill), and only that one is written into the field, so a
    // keystroke never meets an older search on its way.
    var sent by remember { mutableStateOf(app.search) }
    LaunchedEffect(words) {
        snapshotFlow { words.text.toString() }.collect {
            sent = it
            if (it != app.search) app.searchChanged(it)
        }
    }
    LaunchedEffect(app.search) {
        if (app.search != sent) {
            sent = app.search
            words.setTextAndPlaceCursorAtEnd(app.search)
        }
    }
    val field = @Composable {
        SearchBarDefaults.InputField(
            textFieldState = words,
            searchBarState = bar,
            onSearch = { focus.clearFocus() },
            placeholder = { Text("Search documents") },
            leadingIcon = { Icon(painterResource(R.drawable.ic_search), contentDescription = null) },
            trailingIcon = {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    if (words.text.isNotEmpty()) {
                        IconButton(onClick = { words.clearText() }) {
                            Icon(painterResource(R.drawable.ic_close), contentDescription = "Clear search")
                        }
                    }
                    SyncIcon(app.connection.link, app.connection.pending, saving = false, failure = null)
                }
            },
        )
    }
    SearchBar(state = bar, inputField = field, modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp))
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun DocumentList(app: AppModel, pages: Pages<Summary>, selected: String?, open: (String) -> Unit, state: LazyListState) {
    val scope = rememberCoroutineScope()
    val pinned = app.pinnedIds
    val rows = app.rows
    val held = if (app.found == null) rows.count { it.id in pinned } else 0
    LazyColumn(
        state = state,
        contentPadding = PaddingValues(
            start = 16.dp,
            end = 16.dp,
            bottom = 112.dp + WindowInsets.navigationBars.asPaddingValues().calculateBottomPadding(),
        ),
        verticalArrangement = Arrangement.spacedBy(ListItemDefaults.SegmentedGap),
    ) {
        app.failure?.let { failure ->
            item { Banner(failure, Modifier.padding(vertical = 4.dp)) { app.failure = null } }
        }
        item {
            PerfReadout(app.perf, listOf(Perf.Kind.List, Perf.Kind.Search, Perf.Kind.Update), Modifier.padding(vertical = 4.dp))
        }
        if (held > 0) {
            item { Header(R.drawable.ic_push_pin_fill1, "$held pinned on this device") }
        }
        itemsIndexed(rows, key = { _, document -> document.id }) { index, document ->
            if (index == held && held > 0) Header(null, "All documents")
            val shapes = if (index < held) {
                ListItemDefaults.segmentedShapes(index, held)
            } else {
                ListItemDefaults.segmentedShapes(index - held, rows.size - held)
            }
            val isPinned = document.id in pinned
            SwipeRow(
                pinned = isPinned,
                shape = shapes.shape,
                delete = { scope.launch { app.delete(document.id) } },
                pin = { scope.launch { app.togglePin(document.id) } },
                modifier = Modifier.animateItem(),
            ) {
                // The row a tap is opening shows selected until its note is on, as Material
                // marks the item whose detail a list shows.
                SegmentedListItem(
                    selected = document.id == selected || document.id == app.opening?.id,
                    onClick = { open(document.id) },
                    shapes = shapes,
                    leadingContent = { Icon(painterResource(R.drawable.ic_article), contentDescription = null) },
                    supportingContent = { Text(UPDATED.format(Date(document.updatedAt.toLong()))) },
                    trailingContent = { PinToggle(isPinned) { scope.launch { app.togglePin(document.id) } } },
                ) {
                    Text(document.title.ifEmpty { "Untitled" }, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
            }
            if (index == rows.lastIndex) LaunchedEffect(document.id) { pages.loadMore() }
        }
        if (pages.status == Pages.Status.LoadingMore) {
            item {
                Box(Modifier.fillMaxWidth().padding(12.dp), contentAlignment = Alignment.Center) {
                    LoadingIndicator(Modifier.size(36.dp))
                }
            }
        }
    }
}

@Composable
private fun Header(@DrawableRes icon: Int?, label: String) {
    val tone = MaterialTheme.colorScheme.onSurfaceVariant
    Row(Modifier.padding(start = 8.dp, top = 12.dp, bottom = 6.dp), verticalAlignment = Alignment.CenterVertically) {
        icon?.let {
            Icon(painterResource(it), contentDescription = null, tint = tone, modifier = Modifier.size(14.dp))
            Spacer(Modifier.size(6.dp))
        }
        Text(label, style = MaterialTheme.typography.labelLarge, color = tone)
    }
}

@Composable
private fun PinToggle(pinned: Boolean, toggle: () -> Unit) {
    val haptics = LocalHapticFeedback.current
    IconToggleButton(
        checked = pinned,
        onCheckedChange = {
            haptics.performHapticFeedback(if (it) HapticFeedbackType.ToggleOn else HapticFeedbackType.ToggleOff)
            toggle()
        },
    ) {
        Icon(
            painterResource(if (pinned) R.drawable.ic_star_fill1 else R.drawable.ic_star),
            contentDescription = if (pinned) "Unpin document" else "Pin document",
        )
    }
}

/** A row's swipes: toward the start deletes the document, toward the end pins or unpins it. */
@Composable
private fun SwipeRow(pinned: Boolean, shape: Shape, delete: () -> Unit, pin: () -> Unit, modifier: Modifier, content: @Composable () -> Unit) {
    val scope = rememberCoroutineScope()
    val haptics = LocalHapticFeedback.current
    val state = rememberSwipeToDismissBoxState()
    LaunchedEffect(state) {
        snapshotFlow { state.targetValue }.collect {
            if (it != SwipeToDismissBoxValue.Settled) haptics.performHapticFeedback(HapticFeedbackType.GestureThresholdActivate)
        }
    }
    SwipeToDismissBox(
        state = state,
        modifier = modifier,
        onDismiss = { value ->
            haptics.performHapticFeedback(HapticFeedbackType.Confirm)
            if (value == SwipeToDismissBoxValue.EndToStart) delete() else pin()
            scope.launch { state.reset() }
        },
        backgroundContent = {
            val toStart = state.dismissDirection == SwipeToDismissBoxValue.EndToStart
            val colors = MaterialTheme.colorScheme
            Box(
                Modifier.fillMaxSize().clip(shape)
                    .background(if (toStart) colors.errorContainer else colors.tertiaryContainer)
                    .padding(horizontal = 20.dp),
                contentAlignment = if (toStart) Alignment.CenterEnd else Alignment.CenterStart,
            ) {
                if (toStart) {
                    Icon(painterResource(R.drawable.ic_delete), contentDescription = "Delete", tint = colors.onErrorContainer)
                } else {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Icon(painterResource(R.drawable.ic_push_pin_fill1), contentDescription = null, tint = colors.onTertiaryContainer)
                        Spacer(Modifier.size(8.dp))
                        Text(if (pinned) "Unpin" else "Pin", color = colors.onTertiaryContainer, style = MaterialTheme.typography.labelLarge)
                    }
                }
            }
        },
    ) { content() }
}

private val UPDATED = SimpleDateFormat("MMM d, h:mm a", Locale.getDefault())

/**
 * Where the document's writes and the device's link to the deployment stand, as the Expo demo
 * tells it (`demos/notes/native/src/status.ts`).
 */
@Composable
fun StatusPill(link: Connection.Link, pending: Boolean, saving: Boolean, failure: String?, retry: (() -> Unit)? = null) {
    val shown = rememberPhase(link, pending, saving, failure)
    Surface(
        onClick = { retry?.invoke() },
        enabled = failure != null,
        shape = CircleShape,
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
        modifier = Modifier.heightIn(min = 32.dp)
            .semantics { contentDescription = failure?.let { "${shown.label}: $it" } ?: shown.label },
    ) {
        Box(Modifier.padding(horizontal = 12.dp), contentAlignment = Alignment.Center) {
            // Every phase laid out unseen keeps the pill as wide as its widest label, so a change
            // of phase never moves the bar around it.
            Phase.entries.forEach { PhaseContent(it, Modifier.alpha(0f).clearAndSetSemantics {}, pulsing = false) }
            AnimatedContent(shown, transitionSpec = { fadeIn(tween(350)) togetherWith fadeOut(tween(350)) }, label = "phase") {
                PhaseContent(it)
            }
        }
    }
}

/**
 * The phase the status shows: one that holds for less than two frames never reaches the screen.
 * Synced only while the socket is open and the deployment has settled every write
 * (`docs/spec/sync/status.yaml, Inflight`).
 */
@Composable
private fun rememberPhase(link: Connection.Link, pending: Boolean, saving: Boolean, failure: String?): Phase {
    val target = when {
        failure != null -> Phase.Retry
        saving -> Phase.Saving
        link == Connection.Link.Online && pending -> Phase.Syncing
        link == Connection.Link.Online -> Phase.Synced
        link == Connection.Link.Offline -> Phase.Offline
        else -> Phase.Connecting
    }
    var shown by remember { mutableStateOf(target) }
    LaunchedEffect(target) {
        withFrameNanos {}
        withFrameNanos {}
        shown = target
    }
    return shown
}

/** The same status as one icon, for the search field's trailing end; a tap retries only on a failure. */
@Composable
fun SyncIcon(link: Connection.Link, pending: Boolean, saving: Boolean, failure: String?, retry: (() -> Unit)? = null) {
    val shown = rememberPhase(link, pending, saving, failure)
    val pulse = if (shown == Phase.Connecting) {
        rememberInfiniteTransition(label = "pulse")
            .animateFloat(1f, 0.35f, infiniteRepeatable(tween(800), RepeatMode.Reverse), label = "pulse").value
    } else {
        1f
    }
    Box(
        Modifier.size(48.dp)
            .clip(CircleShape)
            .clickable(enabled = failure != null, role = Role.Button) { retry?.invoke() }
            .semantics { contentDescription = failure?.let { "${shown.label}: $it" } ?: shown.label },
        contentAlignment = Alignment.Center,
    ) {
        AnimatedContent(shown, transitionSpec = { fadeIn(tween(350)) togetherWith fadeOut(tween(350)) }, label = "phase") {
            val tint = if (it == Phase.Synced) MaterialTheme.colorScheme.onSurfaceVariant else it.tone()
            Icon(painterResource(it.icon), contentDescription = null, tint = tint, modifier = Modifier.size(24.dp).alpha(if (it == Phase.Connecting) pulse else 1f))
        }
    }
}

enum class Phase(val label: String, @param:DrawableRes val icon: Int) {
    Connecting("Connecting", R.drawable.ic_cloud),
    Synced("Synced", R.drawable.ic_cloud_done),
    Syncing("Syncing", R.drawable.ic_cloud_upload),
    Offline("Saved offline", R.drawable.ic_cloud_off),
    Saving("Saving", R.drawable.ic_cloud_upload),
    Retry("Retry", R.drawable.ic_sync_problem),
}

@Composable
private fun Phase.tone(): Color =
    when (this) {
        Phase.Connecting, Phase.Syncing, Phase.Saving -> MaterialTheme.colorScheme.primary
        Phase.Synced -> Tones.synced
        Phase.Offline -> Tones.offline
        Phase.Retry -> MaterialTheme.colorScheme.error
    }

@Composable
private fun PhaseContent(phase: Phase, modifier: Modifier = Modifier, pulsing: Boolean = true) {
    val pulse = if (pulsing && phase == Phase.Connecting) {
        rememberInfiniteTransition(label = "pulse")
            .animateFloat(1f, 0.35f, infiniteRepeatable(tween(800), RepeatMode.Reverse), label = "pulse").value
    } else {
        1f
    }
    Row(modifier.padding(vertical = 6.dp), verticalAlignment = Alignment.CenterVertically) {
        Icon(painterResource(phase.icon), contentDescription = null, tint = phase.tone(), modifier = Modifier.size(18.dp).alpha(pulse))
        Spacer(Modifier.size(6.dp))
        Text(phase.label, style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

@Composable
fun Banner(message: String, modifier: Modifier = Modifier, dismiss: () -> Unit) {
    Surface(color = MaterialTheme.colorScheme.errorContainer, shape = MaterialTheme.shapes.large, modifier = modifier.fillMaxWidth()) {
        Row(Modifier.padding(start = 16.dp, top = 4.dp, bottom = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon(painterResource(R.drawable.ic_warning), contentDescription = null, modifier = Modifier.size(18.dp))
            Spacer(Modifier.size(12.dp))
            SelectionContainer(Modifier.weight(1f)) { Text(message, style = MaterialTheme.typography.bodyMedium) }
            IconButton(onClick = dismiss) { Icon(painterResource(R.drawable.ic_close), contentDescription = "Dismiss") }
        }
    }
}

@Composable
fun Placeholder(title: String, message: String, error: Boolean = false, action: Pair<String, () -> Unit>? = null) {
    Box(Modifier.fillMaxSize().padding(24.dp), contentAlignment = Alignment.Center) {
        Column(Modifier.widthIn(max = 340.dp), horizontalAlignment = Alignment.CenterHorizontally) {
            Text(title, style = MaterialTheme.typography.titleLarge, textAlign = TextAlign.Center)
            Spacer(Modifier.height(12.dp))
            SelectionContainer {
                Text(
                    message,
                    style = MaterialTheme.typography.bodyLarge,
                    color = if (error) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant,
                    textAlign = TextAlign.Center,
                )
            }
            action?.let { (label, run) ->
                Spacer(Modifier.height(24.dp))
                Button(onClick = run) { Text(label) }
            }
        }
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
fun Loading(label: String) {
    Column(Modifier.fillMaxSize(), verticalArrangement = Arrangement.Center, horizontalAlignment = Alignment.CenterHorizontally) {
        LoadingIndicator()
        Spacer(Modifier.height(12.dp))
        Text(label, style = MaterialTheme.typography.bodyLarge, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

/** The local store's latencies: for each kind, the last span measured and the median so far. */
@Composable
fun PerfReadout(perf: Perf, kinds: List<Perf.Kind>, modifier: Modifier = Modifier) {
    val shown = kinds.mapNotNull { kind ->
        val last = perf.last(kind) ?: return@mapNotNull null
        val median = perf.median(kind) ?: return@mapNotNull null
        "${kind.label} ${ms(last)} (p50 ${ms(median)})"
    }
    Text(
        shown.joinToString("  ·  "),
        style = MaterialTheme.typography.labelSmall,
        fontFamily = FontFamily.Monospace,
        color = Tones.synced,
        minLines = 2,
        maxLines = 2,
        modifier = modifier.fillMaxWidth().semantics { contentDescription = "Local store latency" },
    )
}

private fun ms(value: Double): String = if (value < 10) "%.1f ms".format(value) else "%.0f ms".format(value)
