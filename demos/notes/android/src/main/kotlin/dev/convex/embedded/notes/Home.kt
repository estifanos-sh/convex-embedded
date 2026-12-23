package dev.convex.embedded.notes

import android.net.Uri
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FloatingActionButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch

private enum class HomeMenu { None, Add, More }

/** What Home shows of where sync stands. */
/**
 * The card Home shows of where sync stands, one variant a state it shows: none, a line, a stop
 * that opens its dialog, or an outdated client, which also holds the spaces' first page.
 */
private sealed interface SyncCard {
    data object Hidden : SyncCard

    sealed interface Shown : SyncCard {
        val line: String
    }

    data class Said(override val line: String) : Shown

    data class Outdated(override val line: String) : Shown

    data class Stopped(override val line: String, val sync: SyncState.Stopped) : Shown
}

private fun syncCard(sync: SyncState): SyncCard {
    val line = standing(sync) ?: return SyncCard.Hidden
    return when (sync) {
        is SyncState.Stopped -> SyncCard.Stopped(line, sync)
        is SyncState.Outdated -> SyncCard.Outdated(line)
        else -> SyncCard.Said(line)
    }
}

@Composable
fun HomeScreen(workspace: Workspace) {
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    var menu by remember { mutableStateOf(HomeMenu.None) }

    // Where sync stands, without the unsent count, which moves with every keystroke.
    val card by remember(workspace) {
        workspace.sync.map(::syncCard).distinctUntilChanged()
    }.collectAsStateWithLifecycle(initialValue = syncCard(workspace.sync.value))
    val keysState by workspace.keys.state.collectAsStateWithLifecycle()
    val spacesState by workspace.spaces.state.collectAsStateWithLifecycle()
    val pinsState by workspace.pins.state.collectAsStateWithLifecycle()
    val recentState by workspace.recent.state.collectAsStateWithLifecycle()
    val unsavedState by workspace.unsaved.state.collectAsStateWithLifecycle()

    val locked = keysState.valueOrNull?.locked == true
    val canCompose = remember(spacesState, locked) {
        !locked && spacesState.items.any { it.member.role.canEdit }
    }

    Scaffold(
        containerColor = MaterialTheme.colorScheme.surface,
        contentWindowInsets = WindowInsets(0),
        topBar = {
            Row(
                Modifier
                    .fillMaxWidth()
                    .windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Top + WindowInsetsSides.Horizontal))
                    .padding(start = 16.dp, end = 8.dp, top = 8.dp, bottom = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                Surface(
                    onClick = workspace::openSearch,
                    shape = CircleShape,
                    color = MaterialTheme.colorScheme.surfaceContainerHigh,
                    modifier = Modifier.weight(1f).height(48.dp),
                ) {
                    Row(
                        Modifier.fillMaxSize().padding(horizontal = 16.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        Glyph(
                            Icon.search,
                            size = 20.dp,
                            tint = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                        Text(
                            "Search",
                            style = MaterialTheme.typography.bodyLarge,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
                Box {
                    IconButton(onClick = { menu = HomeMenu.Add }) {
                        Glyph(Icon.new, description = "New space or join")
                    }
                    DropdownMenu(
                        expanded = menu == HomeMenu.Add,
                        onDismissRequest = { menu = HomeMenu.None },
                    ) {
                        DropdownMenuItem(
                            text = { Text("New space") },
                            leadingIcon = { Glyph(Icon.space, size = 20.dp) },
                            onClick = {
                                menu = HomeMenu.None
                                workspace.openOverlay(WorkspaceOverlay.NewSpace())
                            },
                        )
                        DropdownMenuItem(
                            text = { Text("Scan to join") },
                            leadingIcon = { Glyph(Icon.scanCode, size = 20.dp) },
                            onClick = {
                                menu = HomeMenu.None
                                scan(context, { text -> scanned(workspace, text) }) { workspace.showNotice(it) }
                            },
                        )
                    }
                }
                Box {
                    IconButton(onClick = { menu = HomeMenu.More }) {
                        Glyph(Icon.more, description = "More")
                    }
                    DropdownMenu(
                        expanded = menu == HomeMenu.More,
                        onDismissRequest = { menu = HomeMenu.None },
                    ) {
                        DropdownMenuItem(
                            text = {
                                Column {
                                    Text(workspace.name, style = MaterialTheme.typography.labelLarge)
                                    Text(
                                        (card as? SyncCard.Shown)?.line ?: "Up to date",
                                        style = MaterialTheme.typography.bodySmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                }
                            },
                            leadingIcon = { PersonMark(workspace.user, workspace.name, 24.dp) },
                            onClick = {
                                menu = HomeMenu.None
                                workspace.go(Route.Devices)
                            },
                        )
                        HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
                        DropdownMenuItem(
                            text = { Text("Trash") },
                            leadingIcon = { Glyph(Icon.trash, size = 20.dp) },
                            onClick = {
                                menu = HomeMenu.None
                                workspace.openTrash()
                            },
                        )
                        HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
                        DropdownMenuItem(
                            text = { Text("Sign out") },
                            leadingIcon = { Glyph(Icon.signOut, size = 20.dp) },
                            onClick = {
                                menu = HomeMenu.None
                                workspace.onSignOut()
                            },
                        )
                    }
                }
            }
        },
        floatingActionButton = {
            if (canCompose) {
                NewNoteFab(
                    modifier = Modifier.navigationBarsPadding(),
                    onClick = { scope.launch { workspace.createQuickNote() } },
                )
            }
        },
    ) { padding ->
        LazyColumn(
            Modifier.fillMaxSize(),
            contentPadding = PaddingValues(top = padding.calculateTopPadding() + 4.dp, bottom = 112.dp),
        ) {
            val shown = card as? SyncCard.Shown
            if (shown != null) {
                item(key = "standing") {
                    val stopped = (shown as? SyncCard.Stopped)?.sync
                    Surface(
                        onClick = {
                            if (stopped != null) {
                                workspace.openOverlay(WorkspaceOverlay.SyncStopped)
                            }
                        },
                        enabled = stopped != null,
                        color = MaterialTheme.colorScheme.surfaceContainer,
                        shape = RoundedCornerShape(12.dp),
                        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp),
                    ) {
                        Row(
                            Modifier.padding(horizontal = 14.dp, vertical = 10.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            Glyph(
                                if (stopped != null) Icon.refused else Icon.offline,
                                size = 18.dp,
                                tint = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                            Text(
                                shown.line,
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                modifier = Modifier.weight(1f),
                            )
                        }
                    }
                }
            }
            // What of this person's the deployment refused, one card a page or call, naming the
            // page and saying why and what to do; a card opens its page, and Dismiss clears it.
            // Nothing shows until the list's first page lands.
            val unsaved = unsavedState.items
            if (unsaved.isNotEmpty()) {
                item(key = "unsaved-header") { SectionLabel("Not saved") }
                val more = (unsavedState as? PagesState.Loaded)?.tail?.let { it != PagesState.Tail.Exhausted } == true
                val slices = unsaved.size + if (more) 1 else 0
                itemsIndexed(unsaved, key = { _, call -> "unsaved-${call.revId.raw}" }) { index, call ->
                    CardSlice(index, slices) {
                        if (index > 0) CardHairline()
                        UnsavedCard(call, workspace) { scope.launch { workspace.dismiss(call) } }
                    }
                }
                if (more) {
                    item(key = "unsaved-more") {
                        CardSlice(unsaved.size, slices) { MoreRow("More", workspace.unsaved, cardItemColors()) }
                    }
                }
            }
            homeSpacesSection(workspace, spacesState, card is SyncCard.Outdated, locked)
            val pins = pinsState.items.filter { it.trashedAt == null }
            if (pins.isNotEmpty()) {
                item(key = "favorites-header") { SectionLabel("Favorites") }
                item(key = "favorites-card") {
                    SectionCard {
                        pins.forEachIndexed { index, page ->
                            if (index > 0) CardHairline()
                            PageItem(workspace, page)
                        }
                    }
                }
            }
            val recent = recentState.items.filter { it.page.trashedAt == null }.take(5)
            if (recent.isNotEmpty()) {
                item(key = "recent-header") { SectionLabel("Recent") }
                item(key = "recent-card") {
                    SectionCard {
                        recent.forEachIndexed { index, visit ->
                            if (index > 0) CardHairline()
                            PageItem(workspace, visit.page)
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun CardHairline() {
    HorizontalDivider(
        Modifier.padding(start = 56.dp, end = 16.dp),
        thickness = 0.5.dp,
        color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f),
    )
}

private fun LazyListScope.homeSpacesSection(
    workspace: Workspace,
    spacesState: PagesState<SpaceEntry>,
    outdated: Boolean,
    locked: Boolean,
) {
    when (spacesState) {
        is PagesState.FailedFirst -> item(key = "spaces-failed") {
            Empty("Spaces didn’t load", spacesState.failure, action = "Try again" to workspace.spaces::reopen)
        }
        PagesState.LoadingFirst -> if (outdated) {
            item(key = "spaces-outdated") {
                Empty(
                    title = "Update required",
                    line = "This app and server are on different versions.",
                    code = "EMBEDDED_PROTOCOL_MISMATCH",
                )
            }
        } else {
            item(key = "spaces-loading") {
                Box(Modifier.fillMaxWidth().height(96.dp)) { Waiting() }
            }
        }
        is PagesState.Loaded -> if (spacesState.rows.isEmpty() && spacesState.isExhausted) {
            item(key = "spaces-empty") {
                val context = LocalContext.current
                SectionCard(Modifier.padding(top = 8.dp)) {
                    Column(Modifier.padding(20.dp)) {
                        Text(
                            "Create your first space",
                            style = MaterialTheme.typography.titleMedium,
                            color = MaterialTheme.colorScheme.onSurface,
                        )
                        Spacer(Modifier.height(4.dp))
                        Text(
                            "Spaces hold your notes—sealed to your devices or shared with others.",
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                        Spacer(Modifier.height(16.dp))
                        Row(
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Primary("New space", { workspace.openOverlay(WorkspaceOverlay.NewSpace()) }, compact = true)
                            TextButton(
                                onClick = { scan(context, { text -> scanned(workspace, text) }) { workspace.showNotice(it) } },
                            ) {
                                Text("Scan to join")
                            }
                        }
                    }
                }
            }
        } else {
            val spaces = spacesState.rows
            val more = spacesState.tail !is PagesState.Tail.Exhausted
            val slices = spaces.size + if (more) 1 else 0
            itemsIndexed(spaces, key = { _, entry -> entry.space.id.raw }) { index, entry ->
                CardSlice(index, slices, if (index == 0) Modifier.padding(top = 4.dp) else Modifier) {
                    if (index > 0) CardHairline()
                    SpaceItem(workspace, entry, locked)
                }
            }
            if (more) {
                item(key = "spaces-more") {
                    CardSlice(spaces.size, slices, Modifier) {
                        if (spacesState.tail.ahead) {
                            Further(spacesState.pages, spacesState.tail, workspace.spaces::loadMore)
                        } else {
                            MoreRow("More spaces", workspace.spaces, cardItemColors())
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun SpaceItem(workspace: Workspace, entry: SpaceEntry, locked: Boolean) {
    val shownName = entry.name?.shown.orEmpty()
    val sealedAway = entry.name?.name is Sealed.Locked

    ListItem(
        content = {
            Text(
                shownName.ifEmpty { if (entry.space.isPrivate) "Sealed space" else "Untitled space" },
                style = MaterialTheme.typography.bodyLarge,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        },
        supportingContent = {
            Text(
                when {
                    sealedAway -> "Sealed · Locked"
                    else -> listOfNotNull(
                        if (entry.space.isPrivate) "Sealed" else "Shared",
                        if (!entry.member.role.canEdit) "View only" else null,
                    ).joinToString(" · ")
                },
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        },
        leadingContent = {
            Box(
                Modifier
                    .size(40.dp)
                    .background(MaterialTheme.colorScheme.secondaryContainer, RoundedCornerShape(12.dp)),
                contentAlignment = Alignment.Center,
            ) {
                Glyph(
                    if (entry.space.isPrivate) Icon.sealed else Icon.shared,
                    size = Theme.iconLg,
                    tint = MaterialTheme.colorScheme.onSecondaryContainer,
                )
            }
        },
        trailingContent = {
            Glyph(
                Icon.disclosure,
                size = 20.dp,
                tint = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        },
        colors = ListItemDefaults.colors(containerColor = MaterialTheme.colorScheme.surfaceContainerLow),
        modifier = Modifier.clickable { workspace.go(if (sealedAway && locked) Route.Locked else Route.Space(entry.space.id)) },
    )
}

@Composable
private fun PageItem(workspace: Workspace, page: PageRow) {
    val spaceEntry = workspace.entry(page.space)
    val spaceName = spaceEntry?.name?.shown

    ListItem(
        content = {
            Text(
                page.name.ifEmpty { "Untitled" },
                style = MaterialTheme.typography.bodyLarge,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        },
        supportingContent = spaceName?.takeIf { it.isNotEmpty() }?.let {
            { Text(it, maxLines = 1, overflow = TextOverflow.Ellipsis) }
        },
        leadingContent = {
            Box(Modifier.size(32.dp), contentAlignment = Alignment.Center) {
                PageIcon(page.icon, size = 22.dp, fallbackGlyph = true)
            }
        },
        colors = ListItemDefaults.colors(containerColor = MaterialTheme.colorScheme.surfaceContainerLow),
        modifier = Modifier.clickable { workspace.go(Route.Page(page.id, page.space)) },
    )
}

/**
 * One card of "Not saved": its page named and opened once `rev:page` answers it readable, why it was
 * refused and what to do, and a light text Dismiss.
 */
@Composable
private fun UnsavedCard(call: Unsaved, workspace: Workspace, dismiss: () -> Unit) {
    val place = call.page()
    val read = remember(place) {
        place?.let { workspace.client.live<PageRow?>(workspace.scope, "rev:page", mapOf("place" to it)) }
    }
    DisposableEffect(read) { onDispose { read?.close() } }
    val state = read?.state?.collectAsStateWithLifecycle()?.value
    val page = (state as? QueryState.Ready)?.value
    // The page line keeps its height while `rev:page` is out, so the card never moves
    // (demos/notes/lib/refused.ts, unsavedContext).
    val context = when {
        place == null || state is QueryState.Failed -> null
        state is QueryState.Ready -> page?.name?.ifEmpty { "Untitled" }
        else -> ""
    }
    ListItem(
        headlineContent = { Text(call.title(), style = MaterialTheme.typography.titleSmall) },
        supportingContent = {
            Column {
                context?.let {
                    Text(
                        it.ifEmpty { " " },
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurface,
                        maxLines = 1,
                    )
                }
                Text(call.reason(), style = MaterialTheme.typography.bodyMedium)
                call.unexplained()?.let { Details(it) }
            }
        },
        trailingContent = { TextButton(onClick = dismiss) { Text("Dismiss") } },
        colors = cardItemColors(),
        modifier = if (page == null) Modifier else Modifier.clickable { workspace.go(Route.Page(page.id, page.space)) },
    )
}

@Composable
fun NoticeCard(
    title: String,
    line: String,
    action: Pair<String, () -> Unit>,
    other: Pair<String, () -> Unit>? = null,
    code: String? = null,
) {
    Surface(
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
        shape = RoundedCornerShape(16.dp),
        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 6.dp),
    ) {
        Column(Modifier.padding(16.dp)) {
            Text(title, style = MaterialTheme.typography.titleSmall, color = MaterialTheme.colorScheme.onSurface)
            Spacer(Modifier.height(4.dp))
            Text(line, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
            if (code != null) Details(code)
            Spacer(Modifier.height(12.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                Primary(action.first, action.second, compact = true)
                other?.let { (label, run) ->
                    TextButton(onClick = run) { Text(label) }
                }
            }
        }
    }
}

@Composable
fun NewNoteFab(modifier: Modifier = Modifier, onClick: () -> Unit) {
    FloatingActionButton(
        onClick = onClick,
        containerColor = MaterialTheme.colorScheme.primaryContainer,
        contentColor = MaterialTheme.colorScheme.onPrimaryContainer,
        modifier = modifier,
    ) {
        Glyph(R.drawable.ic_edit, description = "New note")
    }
}

private fun scanned(workspace: Workspace, text: String) {
    val link = Uri.parse(text.trim())
    val fragment = link.encodedFragment
    if (link.path?.trimEnd('/') == "/join" && !fragment.isNullOrEmpty()) {
        workspace.openJoin(fragment)
    } else {
        workspace.showNotice(Notice("That isn’t an invite code."))
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SpaceScreen(workspace: Workspace, id: SpaceId) {
    val scope = rememberCoroutineScope()
    val scrollBehavior = TopAppBarDefaults.pinnedScrollBehavior()
    var moreOpen by remember { mutableStateOf(false) }

    val spacesState by workspace.spaces.state.collectAsStateWithLifecycle()
    val space = remember(id) { workspace.space(id) }
    val heldState by space.heldFlow().collectAsStateWithLifecycle()
    val top = remember(id) { space.level(null) }
    val topState by top.state.collectAsStateWithLifecycle()
    val keysState by workspace.keys.state.collectAsStateWithLifecycle()
    val tree by space.tree.collectAsStateWithLifecycle()
    val pinned by workspace.pinned.collectAsStateWithLifecycle()

    val entry = remember(spacesState, heldState, id) {
        spacesState.items.firstOrNull { it.space.id == id } ?: heldState.valueOrNull
    }
    val spaceTitle = entry?.name?.shown?.takeIf { it.isNotEmpty() }
        ?: if (entry?.space?.isPrivate == true) "Sealed space" else "Space"
    val editor = entry?.editable(keysState.valueOrNull) != false
    val writer = entry?.writable != false
    val owner = entry?.member?.role?.isOwner == true

    Scaffold(
        modifier = Modifier.nestedScroll(scrollBehavior.nestedScrollConnection),
        containerColor = MaterialTheme.colorScheme.surface,
        contentWindowInsets = WindowInsets(0),
        topBar = {
            AppTopBar(
                navigation = { Back(workspace) },
                title = spaceTitle,
                leadingTitleIcon = if (entry?.space?.isPrivate == true) Icon.sealed else null,
                scrollBehavior = scrollBehavior,
                actions = {
                    IconButton(onClick = { workspace.openOverlay(WorkspaceOverlay.ShareSpace(id)) }) {
                        Glyph(Icon.shared, description = "Members")
                    }
                    if (owner && editor) {
                        Box {
                            IconButton(onClick = { moreOpen = true }) {
                                Glyph(Icon.more, description = "More")
                            }
                            DropdownMenu(expanded = moreOpen, onDismissRequest = { moreOpen = false }) {
                                DropdownMenuItem(
                                    text = { Text("Delete space", color = MaterialTheme.colorScheme.error) },
                                    leadingIcon = {
                                        Glyph(
                                            Icon.trash,
                                            size = 20.dp,
                                            tint = MaterialTheme.colorScheme.error,
                                        )
                                    },
                                    onClick = {
                                        moreOpen = false
                                        workspace.openOverlay(WorkspaceOverlay.ConfirmDeleteSpace(id, spaceTitle))
                                    },
                                )
                            }
                        }
                    }
                },
            )
        },
        floatingActionButton = {
            if (editor) {
                NewNoteFab(
                    modifier = Modifier.navigationBarsPadding(),
                    onClick = { scope.launch { workspace.createPage(id, null, replace = false) } },
                )
            }
        },
    ) { padding ->
        LazyColumn(
            Modifier.fillMaxSize(),
            contentPadding = PaddingValues(top = padding.calculateTopPadding() + 4.dp, bottom = 112.dp),
        ) {
            when {
                entry == null || topState is PagesState.LoadingFirst -> item(key = "loading") {
                    Box(Modifier.fillMaxWidth().height(96.dp)) { Waiting() }
                }
                topState.failureOrNull != null && tree.isEmpty() -> item(key = "failed") {
                    topState.failureOrNull?.let { err ->
                        Empty("This space didn’t load", err, action = "Try again" to space::reopen)
                    }
                }
                tree.isEmpty() -> item(key = "empty") {
                    Empty("No notes yet", null)
                }
                else -> itemsIndexed(tree, key = { _, line -> line.key }) { index, line ->
                    val depth = when (line) {
                        is TreeLine.Page -> line.row.depth
                        is TreeLine.More -> line.depth
                    }
                    CardSlice(index, tree.size) {
                        if (index > 0) {
                            HorizontalDivider(
                                Modifier.padding(start = 16.dp + 16.dp * depth, end = 16.dp),
                                thickness = 0.5.dp,
                                color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f),
                            )
                        }
                        when (line) {
                            is TreeLine.Page -> TreeItem(
                                workspace = workspace,
                                entry = entry,
                                space = space,
                                row = line.row,
                                expanded = space.expanded(line.row.page),
                                isPinned = line.row.page in pinned,
                                editable = editor,
                                writable = writer,
                            )
                            // The top level closes the list, so it reads on as its end composes; a
                            // level inside it ends above its next sibling, so it keeps its row to press.
                            is TreeLine.More -> if (depth == 0 && line.tail.ahead) {
                                Further(line.pages, line.tail, space.level(line.parent)::loadMore)
                            } else MoreRow(
                                "More notes",
                                space.level(line.parent),
                                ListItemDefaults.colors(containerColor = MaterialTheme.colorScheme.surfaceContainerLow),
                                Modifier.padding(start = 16.dp * depth),
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun TreeItem(
    workspace: Workspace,
    entry: SpaceEntry,
    space: SpaceModel,
    row: TreeRow,
    expanded: Boolean,
    isPinned: Boolean,
    editable: Boolean,
    writable: Boolean,
) {
    val scope = rememberCoroutineScope()
    val haptics = LocalHapticFeedback.current
    var menu by remember { mutableStateOf(false) }
    val turned by animateFloatAsState(if (expanded) 90f else 0f, tween(Theme.motionQuick), label = "chevron")
    val untitled = row.row.name.isEmpty()

    ListItem(
        content = {
            Text(
                row.row.name.ifEmpty { "Untitled" },
                style = MaterialTheme.typography.bodyLarge,
                color = if (untitled) MaterialTheme.colorScheme.onSurfaceVariant else MaterialTheme.colorScheme.onSurface,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        },
        leadingContent = {
            Row(
                Modifier.padding(start = 16.dp * row.depth),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Box(
                    Modifier
                        .size(24.dp)
                        .clip(CircleShape)
                        .clickable { space.toggle(row.page) },
                    contentAlignment = Alignment.Center,
                ) {
                    Glyph(
                        Icon.disclosure,
                        size = 18.dp,
                        tint = MaterialTheme.colorScheme.onSurfaceVariant,
                        description = if (expanded) "Hide subpages" else "Show subpages",
                        modifier = Modifier.rotate(turned),
                    )
                }
                Spacer(Modifier.width(4.dp))
                PageIcon(row.row.icon, size = 22.dp, fallbackGlyph = true)
            }
        },
        trailingContent = {
            Box {
                IconButton(onClick = { menu = true }, modifier = Modifier.size(36.dp)) {
                    Glyph(
                        Icon.more,
                        size = 18.dp,
                        tint = MaterialTheme.colorScheme.onSurfaceVariant,
                        description = "More",
                    )
                }
                DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                    DropdownMenuItem(
                        text = { Text(if (isPinned) "Remove from favorites" else "Add to favorites") },
                        leadingIcon = { Glyph(if (isPinned) Icon.favorited else Icon.favorite, size = 20.dp) },
                        onClick = {
                            menu = false
                            scope.launch { workspace.pin(row.page) }
                        },
                    )
                    if (editable) {
                        DropdownMenuItem(
                            text = { Text("New subpage") },
                            leadingIcon = { Glyph(Icon.new, size = 20.dp) },
                            onClick = {
                                menu = false
                                space.expand(row.page)
                                scope.launch { workspace.createPage(entry.space.id, row.page, replace = false) }
                            },
                        )
                    }
                    if (writable) {
                        for ((step, label) in listOf(
                            TreeRow.Step.Up to "Move up",
                            TreeRow.Step.Down to "Move down",
                            TreeRow.Step.In to "Move into page above",
                            TreeRow.Step.Out to "Move out a level",
                        )) {
                            if (row.moved(step) == null) continue
                            DropdownMenuItem(
                                text = { Text(label) },
                                onClick = {
                                    menu = false
                                    scope.launch { workspace.move(row, step) }
                                },
                            )
                        }
                        HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
                        DropdownMenuItem(
                            text = { Text("Move to Trash", color = MaterialTheme.colorScheme.error) },
                            leadingIcon = {
                                Glyph(Icon.trash, size = 20.dp, tint = MaterialTheme.colorScheme.error)
                            },
                            onClick = {
                                menu = false
                                scope.launch { workspace.trashPage(row.page) }
                            },
                        )
                    }
                }
            }
        },
        colors = ListItemDefaults.colors(containerColor = MaterialTheme.colorScheme.surfaceContainerLow),
        modifier = Modifier.combinedClickable(
            onClick = { workspace.go(Route.Page(row.page, entry.space.id)) },
            onLongClick = {
                haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                menu = true
            },
        ),
    )
}

/**
 * A new space: its name, and who can read it. Every space, shared or sealed, names its keyring,
 * which only a device holding its account's key roots (docs/spec/sync/keys.yaml, Rooted;
 * docs/spec/fields/sealed.yaml, Call), so a phone not added yet is offered the way in instead: what
 * the dialog shows is derived from the keys' state, never stored beside it.
 */
@Composable
fun NewSpaceDialog(workspace: Workspace, modal: WorkspaceOverlay.NewSpace) {
    val keysState by workspace.keys.state.collectAsStateWithLifecycle()
    val keys = keysState
    val unlocked = keys is QueryState.Ready && !keys.value.locked
    AlertDialog(
        onDismissRequest = workspace::closeOverlay,
        title = { Text("New space") },
        text = {
            when {
                keys is QueryState.Asked -> Waiting()
                keys is QueryState.Failed -> Text(
                    keys.failure.message,
                    style = MaterialTheme.typography.bodyMedium,
                )
                !unlocked -> Column {
                    Text(
                        "Add this phone from a device that already opens your sealed spaces to make a space here.",
                        style = MaterialTheme.typography.bodyMedium,
                    )
                    Spacer(Modifier.height(8.dp))
                    TextButton(onClick = {
                        workspace.closeOverlay()
                        workspace.go(Route.Locked)
                    }) {
                        Text("Add this phone")
                    }
                }
                else -> Column {
                    OutlinedTextField(
                        value = modal.name,
                        onValueChange = { workspace.updateNewSpace(name = it) },
                        placeholder = { Text("Name") },
                        singleLine = true,
                        shape = MaterialTheme.shapes.medium,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    Spacer(Modifier.height(16.dp))
                    SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
                        SegmentedButton(
                            selected = modal.kind == SpaceKind.Shared,
                            onClick = { workspace.updateNewSpace(kind = SpaceKind.Shared) },
                            shape = SegmentedButtonDefaults.itemShape(0, 2),
                        ) {
                            Text("Shared")
                        }
                        SegmentedButton(
                            selected = modal.kind == SpaceKind.Private,
                            onClick = { workspace.updateNewSpace(kind = SpaceKind.Private) },
                            shape = SegmentedButtonDefaults.itemShape(1, 2),
                        ) {
                            Text("Sealed")
                        }
                    }
                    Spacer(Modifier.height(10.dp))
                    Text(
                        if (modal.kind == SpaceKind.Private) {
                            "End-to-end sealed on members’ own devices."
                        } else {
                            "Share with a link and search across pages."
                        },
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
        },
        confirmButton = {
            if (unlocked) {
                TextButton(
                    onClick = workspace::submitNewSpace,
                    enabled = modal.name.isNotBlank() && !modal.creating,
                ) {
                    Text("Create")
                }
            }
        },
        dismissButton = {
            TextButton(onClick = workspace::closeOverlay, enabled = !modal.creating) {
                Text("Cancel")
            }
        },
    )
}
