package dev.convex.embedded.notes

import android.net.Uri
import androidx.compose.ui.platform.LocalContext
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
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FloatingActionButton
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TextField
import androidx.compose.material3.SheetValue
import androidx.compose.material3.rememberBottomSheetState
import androidx.compose.runtime.Composable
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
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch

/**
 * Home: what needs this person first, as a Material card with its action on it (a refused edit,
 * this phone waiting to be added), then their spaces, favorites and the pages opened last. A space
 * shows its count once all of it has arrived, and progress until then, never a guess. The one line
 * under the title says where the edits stand only when there is something to say.
 */
@Composable
fun HomeScreen(workspace: Workspace, menu: () -> Unit) {
    val scope = rememberCoroutineScope()
    var creating by remember { mutableStateOf(false) }
    var choosing by remember { mutableStateOf(false) }
    val app = workspace.app
    Scaffold(
        containerColor = MaterialTheme.colorScheme.surface,
        contentWindowInsets = WindowInsets(0),
        topBar = {
            Bar(
                navigation = { IconButton(onClick = menu) { Glyph(R.drawable.ic_menu, description = "Menu") } },
                actions = { IconButton(onClick = { workspace.go(Route.Search) }) { Glyph(Icon.search, description = "Search") } },
            )
        },
        floatingActionButton = {
            if (workspace.spaces.results.isNotEmpty()) Pen(Modifier.navigationBarsPadding(), "New page") { choosing = true }
        },
    ) { padding ->
        LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(top = padding.calculateTopPadding(), bottom = 120.dp)) {
            standing(app.connection, app.session)?.let { line ->
                item(key = "standing") {
                    Text(
                        line,
                        Modifier.padding(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 12.dp),
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
            if (workspace.locked) {
                item(key = "locked") {
                    Card(
                        "Add this phone to open your sealed spaces",
                        "Shared spaces work already. Sealed ones open once a phone you use adds this one.",
                        "Add this phone" to { workspace.go(Route.Locked) },
                    )
                }
            }
            workspace.refusal?.let { refusal ->
                item(key = "refusal") {
                    Card(
                        "Your edit to ${refusal.title} wasn’t saved",
                        "${refusal.revision.reason()} It’s kept in the page’s history.",
                        "Review" to { workspace.page(refusal.page, refusal.space).review(refusal.revision) },
                        "Later" to { workspace.refusal = null },
                    )
                }
            }
            spaces(workspace) { creating = true }
            val pins = workspace.pins.results.filter { it.trashedAt == null }
            if (pins.isNotEmpty()) {
                item(key = "favorites") { Subheader("Favorites") }
                items(pins, key = { "pin:" + it.id }) { page -> PageItem(workspace, page) }
            }
            val recent = workspace.recent.results.filter { it.page.trashedAt == null }.take(5)
            if (recent.isNotEmpty()) {
                item(key = "recent") { Subheader("Recent") }
                items(recent, key = { "recent:" + it.page.id }) { visit -> PageItem(workspace, visit.page) }
            }
        }
    }
    if (choosing) {
        NewPageSheet(workspace, close = { choosing = false }) {
            choosing = false
            creating = true
        }
    }
    if (creating) {
        NewSpace(workspace, close = { creating = false }) { private, title ->
            scope.launch {
                workspace.createSpace(private, title)
                creating = false
            }
        }
    }
}

private fun LazyListScope.spaces(workspace: Workspace, create: () -> Unit) {
    val spaces = workspace.spaces
    val failure = spaces.failure
    when {
        spaces.results.isEmpty() && failure != null -> item(key = "spaces-failed") {
            Empty("Your spaces didn’t load", failure, action = "Try again" to spaces::reopen)
        }
        // A deployment of another wire contract answers no first page until the two match
        // (docs/spec/sync/replication.yaml, Mismatch), so the wait shows why, with its code.
        spaces.status == Pages.Status.LoadingFirstPage && workspace.app.connection.outdated -> item(key = "spaces-outdated") {
            Empty(
                "Needs an update",
                "This app and its server are on different versions, so nothing can load yet. It carries on by itself once they match.",
                failure = Failure.Unsaid("EMBEDDED_PROTOCOL_MISMATCH"),
            )
        }
        spaces.status == Pages.Status.LoadingFirstPage -> item(key = "spaces-loading") { Box(Modifier.fillMaxWidth().height(96.dp)) { Waiting() } }
        spaces.results.isEmpty() -> item(key = "spaces-empty") {
            val context = LocalContext.current
            Column(Modifier.fillMaxWidth().padding(horizontal = 24.dp, vertical = 32.dp)) {
                Text("Make your first space", style = MaterialTheme.typography.titleMedium, color = MaterialTheme.colorScheme.onSurface)
                Spacer(Modifier.height(4.dp))
                Text(
                    "A space holds your pages. Seal it to your own devices, or share it with people you invite.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Spacer(Modifier.height(20.dp))
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                    Primary("New space", create, compact = true)
                    TextButton(onClick = { scan(context, { text -> scanned(workspace, text) }) { workspace.notice = it } }) {
                        Text("Scan to join", color = MaterialTheme.colorScheme.onSurface)
                    }
                }
            }
        }
        else -> items(spaces.results, key = { "space:" + it.space.id }) { entry -> SpaceItem(workspace, entry) }
    }
}

/**
 * A space as Home lists it: a glyph for sealed or shared, its name, and under it the same words,
 * whether this account only views it, and how many pages it holds once all have arrived.
 */
@Composable
private fun SpaceItem(workspace: Workspace, entry: SpaceEntry) {
    val space = workspace.space(entry.space.id)
    val name = workspace.name(entry)
    val arrived = space.pages.status == Pages.Status.Exhausted
    val count = if (arrived) space.pages.results.count { it.trashedAt == null && it.id != entry.space.home } else null
    val sealedAway = entry.space.private && workspace.locked
    ListItem(
        content = { Text(name.ifEmpty { if (entry.space.private) "Sealed space" else "Untitled space" }, maxLines = 1, overflow = TextOverflow.Ellipsis) },
        supportingContent = {
            Text(
                when {
                    sealedAway -> "Sealed · opens once this phone is added"
                    space.pages.failure != null -> "Didn’t load. Open it to try again."
                    else -> listOfNotNull(
                        if (entry.space.private) "Sealed" else "Shared",
                        if (entry.member.role == "viewer") "View only" else null,
                        count?.takeIf { it > 0 }?.let { counted(it, "page") },
                    ).joinToString(" · ")
                },
            )
        },
        leadingContent = {
            Box(
                Modifier.size(40.dp).background(MaterialTheme.colorScheme.surfaceContainerHighest, RoundedCornerShape(12.dp)),
                contentAlignment = Alignment.Center,
            ) {
                Glyph(if (entry.space.private) Icon.sealed else Icon.shared, size = Theme.iconLg)
            }
        },
        trailingContent = if (count == null && !sealedAway && space.pages.failure == null) {
            { CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp, color = MaterialTheme.colorScheme.onSurfaceVariant) }
        } else {
            null
        },
        colors = ListItemDefaults.colors(containerColor = MaterialTheme.colorScheme.surface),
        modifier = Modifier.clickable { workspace.go(Route.Space(entry.space.id)) },
    )
}

/** A page as Favorites and Recent list it: its name, and the space it is in. */
@Composable
private fun PageItem(workspace: Workspace, page: PageRow) {
    val space = workspace.entry(page.space)?.let(workspace::name)
    ListItem(
        content = { Text(page.name.ifEmpty { "Untitled" }, maxLines = 1, overflow = TextOverflow.Ellipsis) },
        supportingContent = space?.takeIf { it.isNotEmpty() }?.let { { Text(it, maxLines = 1, overflow = TextOverflow.Ellipsis) } },
        leadingContent = page.icon?.takeIf { it.isNotEmpty() }?.let { { PageIcon(it) } },
        colors = ListItemDefaults.colors(containerColor = MaterialTheme.colorScheme.surface),
        modifier = Modifier.clickable { workspace.go(Route.Page(page.id, page.space)) },
    )
}

/** Material's filled card on porcelain: what needs this person, and its actions on it. */
@Composable
fun Card(title: String, line: String, action: Pair<String, () -> Unit>, other: Pair<String, () -> Unit>? = null) {
    Column(
        Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp)
            .background(MaterialTheme.colorScheme.surfaceContainerHighest, RoundedCornerShape(16.dp))
            .padding(16.dp),
    ) {
        Text(title, style = MaterialTheme.typography.titleMedium, color = MaterialTheme.colorScheme.onSurface)
        Spacer(Modifier.height(4.dp))
        Text(line, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
        Spacer(Modifier.height(14.dp))
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            Primary(action.first, action.second, compact = true)
            other?.let { (label, run) -> TextButton(onClick = run) { Text(label, color = MaterialTheme.colorScheme.onSurface) } }
        }
    }
}

/** The floating action button: the pen in ink, Material's 56 with its 16 corners. */
@Composable
fun Pen(modifier: Modifier, description: String, run: () -> Unit) {
    FloatingActionButton(
        onClick = run,
        containerColor = palette.accentBase,
        contentColor = palette.contentOnAccent,
        shape = RoundedCornerShape(16.dp),
        modifier = modifier,
    ) { Glyph(R.drawable.ic_edit, description = description) }
}

/** Where a new page goes: a modal bottom sheet of the spaces this person can write in, and a new space. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun NewPageSheet(workspace: Workspace, close: () -> Unit, space: () -> Unit) {
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    ModalBottomSheet(onDismissRequest = close, sheetState = rememberBottomSheetState(SheetValue.Hidden, setOf(SheetValue.Hidden, SheetValue.Expanded))) {
        Text("New page in", style = MaterialTheme.typography.titleLarge, modifier = Modifier.padding(horizontal = 24.dp).padding(bottom = 8.dp))
        for (entry in workspace.spaces.results.filter { it.member.role != "viewer" && !(it.space.private && workspace.locked) }) {
            ListItem(
                content = { Text(workspace.name(entry).ifEmpty { if (entry.space.private) "Sealed space" else "Untitled space" }) },
                colors = ListItemDefaults.colors(containerColor = MaterialTheme.colorScheme.surfaceContainerLow),
                modifier = Modifier.clickable {
                    close()
                    scope.launch { workspace.createPage(entry.space.id, null, replace = false) }
                }.padding(horizontal = 8.dp),
            )
        }
        ListItem(
            content = { Text("A new space") },
            colors = ListItemDefaults.colors(containerColor = MaterialTheme.colorScheme.surfaceContainerLow),
            modifier = Modifier.clickable(onClick = space).padding(horizontal = 8.dp),
        )
        ListItem(
            content = { Text("Scan to join") },
            colors = ListItemDefaults.colors(containerColor = MaterialTheme.colorScheme.surfaceContainerLow),
            modifier = Modifier.clickable {
                close()
                scan(context, { text -> scanned(workspace, text) }) { workspace.notice = it }
            }.padding(horizontal = 8.dp),
        )
        Spacer(Modifier.height(24.dp))
    }
}

/**
 * A scanned invite link, `<origin>/join#<text>`, opened as the system opens one (`docs/spec/sync/keys.yaml`, Invited).
 */
private fun scanned(workspace: Workspace, text: String) {
    val link = Uri.parse(text.trim())
    val fragment = link.encodedFragment
    if (link.path?.trimEnd('/') == "/join" && !fragment.isNullOrEmpty()) {
        workspace.app.join(fragment)
    } else {
        workspace.notice = Notice("That isn’t an invite code. Scan the one a member of the space shows you.")
    }
}

/**
 * One space: its pages as their tree, a level 16 deeper each, a subtree folding at its chevron.
 * Share opens the members; the menu opens the space's own page, where its name is written.
 */
@Composable
fun SpaceScreen(workspace: Workspace, id: String) {
    val scope = rememberCoroutineScope()
    var menu by remember { mutableStateOf(false) }
    val entry = workspace.entry(id)
    val space = workspace.space(id)
    val editor = entry?.member?.role != "viewer"
    Scaffold(
        containerColor = MaterialTheme.colorScheme.surface,
        contentWindowInsets = WindowInsets(0),
        topBar = {
            Bar(navigation = { Back(workspace) }) {
                IconButton(onClick = { workspace.sharing = id }) { Glyph(Icon.shared, description = "Members") }
                Box {
                    IconButton(onClick = { menu = true }) { Glyph(Icon.more, description = "More") }
                    DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                        entry?.space?.home?.let { home ->
                            DropdownMenuItem(text = { Text("Open the space’s own page") }, onClick = {
                                menu = false
                                workspace.go(Route.Page(home, id))
                            })
                        }
                    }
                }
            }
        },
        floatingActionButton = {
            if (editor) Pen(Modifier.navigationBarsPadding(), "New page") { scope.launch { workspace.createPage(id, null, replace = false) } }
        },
    ) { padding ->
        LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(top = padding.calculateTopPadding(), bottom = 120.dp)) {
            item(key = "title") {
                LargeTitle(
                    entry?.let(workspace::name)?.ifEmpty { null } ?: if (entry?.space?.private == true) "Sealed space" else "Untitled space",
                    if (entry?.space?.private == true) "Sealed. Only members’ own devices can read it." else null,
                )
            }
            val tree = entry?.let { space.tree(it) }
            val rows = tree?.rows?.filter { it.page != entry.space.home && it.row != null }.orEmpty()
            when {
                entry == null || space.pages.status == Pages.Status.LoadingFirstPage -> item(key = "loading") { Box(Modifier.fillMaxWidth().height(96.dp)) { Waiting() } }
                space.pages.failure != null && rows.isEmpty() -> item(key = "failed") {
                    space.pages.failure?.let { Empty("This space didn’t load", it, action = "Try again" to space::reopen) }
                }
                rows.isEmpty() -> item(key = "empty") {
                    Empty(
                        "No pages yet",
                        if (editor) "Start the first one with the pen." else "Pages its members write show up here.",
                    )
                }
                else -> items(rows, key = { "page:" + it.page }) { row -> TreeItem(workspace, entry, space, row) }
            }
        }
    }
    if (workspace.sharing == id) ShareDialog(workspace, id) { workspace.sharing = null }
}

/**
 * A page in its space's tree: indented 16 a level, a chevron that turns as its subtree opens, its
 * icon and name. A long press opens its menu: favorite, a subpage, a move, Trash.
 */
@Composable
private fun TreeItem(workspace: Workspace, entry: SpaceEntry, space: SpaceModel, row: TreeRow) {
    val scope = rememberCoroutineScope()
    val haptics = LocalHapticFeedback.current
    var menu by remember { mutableStateOf(false) }
    val turned by animateFloatAsState(if (row.page in space.collapsed) 0f else 90f, tween(Theme.motionQuick), label = "chevron")
    val editable = entry.member.role != "viewer"
    Box {
        ListItem(
            content = {
                Text(
                    row.row?.name?.ifEmpty { "Untitled" }.orEmpty(),
                    color = if (row.row?.name.isNullOrEmpty()) MaterialTheme.colorScheme.onSurfaceVariant else MaterialTheme.colorScheme.onSurface,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            },
            leadingContent = {
                Row(Modifier.padding(start = 16.dp * row.depth), verticalAlignment = Alignment.CenterVertically) {
                    Box(
                        Modifier.size(32.dp).clip(RoundedCornerShape(16.dp)).clickable(enabled = row.children) { space.toggle(row.page) },
                        contentAlignment = Alignment.Center,
                    ) {
                        if (row.children) {
                            Glyph(
                                Icon.disclosure,
                                size = 20.dp,
                                tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                description = if (row.page in space.collapsed) "Show subpages" else "Hide subpages",
                                modifier = Modifier.rotate(turned),
                            )
                        }
                    }
                    row.row?.icon?.takeIf { it.isNotEmpty() }?.let {
                        Spacer(Modifier.width(4.dp))
                        PageIcon(it)
                    }
                }
            },
            colors = ListItemDefaults.colors(containerColor = MaterialTheme.colorScheme.surface),
            modifier = Modifier.combinedClickable(
                onClick = { workspace.go(Route.Page(row.page, entry.space.id)) },
                onLongClick = {
                    haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                    menu = true
                },
            ),
        )
        DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
            val pinned = row.page in workspace.pinned
            DropdownMenuItem(text = { Text(if (pinned) "Remove from favorites" else "Add to favorites") }, onClick = {
                menu = false
                scope.launch { workspace.pin(row.page) }
            })
            if (editable) {
                DropdownMenuItem(text = { Text("New subpage") }, onClick = {
                    menu = false
                    space.collapsed.remove(row.page)
                    scope.launch { workspace.createPage(entry.space.id, row.page, replace = false) }
                })
                val tree = space.tree(entry)
                for ((step, label) in listOf(PageTree.Step.Up to "Move up", PageTree.Step.Down to "Move down", PageTree.Step.In to "Move into the page above", PageTree.Step.Out to "Move out a level")) {
                    if (tree.moved(row.page, step) == null) continue
                    DropdownMenuItem(text = { Text(label) }, onClick = {
                        menu = false
                        scope.launch { workspace.move(entry.space.id, row.page, step) }
                    })
                }
                DropdownMenuItem(text = { Text("Move to Trash") }, onClick = {
                    menu = false
                    scope.launch { workspace.trashPage(row.page) }
                })
            }
        }
    }
}

/** A new space: its name, and whether it is shared with the people invited or sealed to its members' devices. */
@Composable
private fun NewSpace(workspace: Workspace, close: () -> Unit, create: (Boolean, String) -> Unit) {
    var title by remember { mutableStateOf("") }
    var private by remember { mutableStateOf(false) }
    AlertDialog(
        onDismissRequest = close,
        title = { Text("New space") },
        text = {
            Column {
                TextField(value = title, onValueChange = { title = it }, label = { Text("Name") }, singleLine = true, modifier = Modifier.fillMaxWidth())
                Spacer(Modifier.height(20.dp))
                SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
                    SegmentedButton(selected = !private, onClick = { private = false }, shape = SegmentedButtonDefaults.itemShape(0, 2)) { Text("Shared") }
                    SegmentedButton(selected = private, onClick = { private = true }, shape = SegmentedButtonDefaults.itemShape(1, 2)) { Text("Sealed") }
                }
                Spacer(Modifier.height(12.dp))
                Text(
                    if (private) "Only its members’ own devices can read its pages. The server holds them sealed." else "Members see each other’s edits as they’re made.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        },
        confirmButton = { TextButton(onClick = { create(private, title.trim()) }, enabled = title.isNotBlank() && !workspace.creating) { Text("Create") } },
        dismissButton = { TextButton(onClick = close) { Text("Cancel") } },
    )
}
