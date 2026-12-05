package dev.convex.embedded.notes

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.offset
import androidx.compose.material3.FloatingActionButton
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.IconButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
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
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch

/**
 * The sidebar (§8.2): search, this device's favorites and recent pages, each space with its page
 * tree, then Trash and Settings. [compact] is the phone's root list, the same content full width
 * under Material's top search bar, which holds the account, its status and Settings, with compose
 * as a floating action button, and with nothing to list an empty state in its place; wide, the
 * account row and a search field head the list.
 */
@Composable
fun Sidebar(workspace: Workspace, modifier: Modifier = Modifier, compact: Boolean = false) {
    val scope = rememberCoroutineScope()
    var creating by remember { mutableStateOf(false) }
    val route = workspace.route
    val open = (route as? Route.Page)?.id
    Box(modifier.background(palette.backgroundPrimary)) {
        Column(Modifier.fillMaxSize()) {
            if (compact) HomeBar(workspace) else Account(workspace, compact)
            val pins = workspace.pins.results.filter { it.trashedAt == null }
            val recent = workspace.recent.results.filter { it.page.trashedAt == null }.take(5)
            val bare = compact && !workspace.locked && pins.isEmpty() && recent.isEmpty() && workspace.spaces.results.isEmpty()
            val unavailable = workspace.spaces.failure
            if (bare && unavailable != null) {
                Empty(
                    Icon.refused,
                    "Your spaces are unavailable",
                    unavailable,
                    Modifier.weight(1f).padding(bottom = fabRoom),
                    action = "Try again" to workspace.spaces::reopen,
                )
            } else if (bare && workspace.spaces.status == Pages.Status.LoadingFirstPage) {
                Waiting(Modifier.weight(1f).padding(bottom = fabRoom))
            } else if (bare) {
                Empty(
                    Icon.space,
                    "No spaces yet",
                    "A space holds pages: shared with the people you invite, or private and end-to-end encrypted.",
                    Modifier.weight(1f).padding(bottom = fabRoom),
                    action = "New space" to { creating = true },
                )
            } else LazyColumn(Modifier.weight(1f).padding(horizontal = 8.dp)) {
                if (!compact) item(key = "search") {
                    Surface(
                        color = palette.backgroundHover,
                        shape = RoundedCornerShape(Theme.radiusPill),
                        modifier = Modifier.fillMaxWidth().padding(vertical = Theme.spaceSm).clip(RoundedCornerShape(Theme.radiusPill)).clickable { workspace.go(Route.Search) },
                    ) {
                        Row(Modifier.height(44.dp).padding(horizontal = 14.dp), verticalAlignment = Alignment.CenterVertically) {
                            Glyph(Icon.search, size = Theme.iconMd, tint = palette.contentTertiary)
                            Spacer(Modifier.width(10.dp))
                            Text("Search", style = Type.body, color = palette.contentTertiary)
                        }
                    }
                }
                if (workspace.locked) {
                    item(key = "locked") {
                        Line(Icon.sealed, "This device is locked", selected = route == Route.Locked, tint = palette.statusSealed) { workspace.go(Route.Locked) }
                    }
                }
                if (pins.isNotEmpty()) {
                    item(key = "favorites") { Section("Favorites") }
                    items(pins, key = { "pin:" + it.id }) { page ->
                        PageLine(page, depth = 0, selected = page.id == open) { workspace.go(Route.Page(page.id, page.space), replace = !compact) }
                    }
                }
                if (recent.isNotEmpty()) {
                    item(key = "recent") { Section("Recent") }
                    items(recent, key = { "recent:" + it.page.id }) { visit ->
                        PageLine(visit.page, depth = 0, selected = false) { workspace.go(Route.Page(visit.page.id, visit.page.space), replace = !compact) }
                    }
                }
                for (entry in workspace.spaces.results) {
                    val space = workspace.space(entry.space.id)
                    item(key = "space:" + entry.space.id) {
                        SpaceHeader(workspace, entry, compact)
                    }
                    val tree = space.tree(entry)
                    items(tree.rows.filter { it.page != entry.space.home && it.row != null }, key = { "page:" + it.page }) { row ->
                        TreeLine(workspace, entry, space, row, selected = row.page == open, compact = compact)
                    }
                }
                item(key = "spaces") {
                    when {
                        unavailable != null && workspace.spaces.results.isEmpty() -> Column(Modifier.padding(12.dp)) {
                            Text("Your spaces are unavailable", style = Type.headline, color = palette.contentPrimary)
                            Spacer(Modifier.height(Theme.spaceXs))
                            Text(unavailable, style = Type.body, color = palette.contentSecondary)
                        }
                        workspace.spaces.status == Pages.Status.LoadingFirstPage -> Box(Modifier.fillMaxWidth().height(96.dp)) { Waiting() }
                        workspace.spaces.results.isEmpty() -> Column(Modifier.padding(12.dp)) {
                            Text("No spaces yet", style = Type.headline, color = palette.contentPrimary)
                            Spacer(Modifier.height(Theme.spaceXs))
                            Text("A space holds pages. Make one for yourself, or share it.", style = Type.body, color = palette.contentSecondary)
                        }
                        else -> Unit
                    }
                    Line(Icon.new, "New space", tint = palette.contentTertiary) { creating = true }
                }
                if (compact) {
                    item(key = "end") {
                        Spacer(Modifier.height(Theme.spaceLg))
                        Line(Icon.trash, "Trash") { workspace.go(Route.Trash, replace = false) }
                        Spacer(Modifier.height(fabRoom))
                    }
                }
            }
            if (!compact) {
                HorizontalDivider(color = palette.lineWhisper)
                Column(Modifier.padding(8.dp)) {
                    Line(Icon.trash, "Trash", selected = route == Route.Trash) { workspace.go(Route.Trash, replace = true) }
                    Line(Icon.settings, "Settings", selected = route == Route.Settings) { workspace.go(Route.Settings, replace = true) }
                }
            }
        }
        if (compact) Compose(workspace, Modifier.align(Alignment.BottomEnd)) { creating = true }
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

/** A wide sidebar's account row: the avatar, the name, the status glyph, and the account's menu. */
@Composable
private fun Account(workspace: Workspace, compact: Boolean) {
    var menu by remember { mutableStateOf(false) }
    Box(Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 8.dp)) {
        Row(
            Modifier.fillMaxWidth().clip(RoundedCornerShape(Theme.radiusSmall)).clickable { menu = true }.height(Theme.layoutTouchAndroid).padding(horizontal = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Avatar(workspace.name, 24.dp)
            Spacer(Modifier.width(Theme.spaceSm))
            Text(workspace.name, style = Type.label, color = palette.contentPrimary, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
            Spacer(Modifier.width(Theme.spaceSm))
            StatusGlyph(workspace.app.connection, workspace.app.session)
            Spacer(Modifier.weight(1f))
            Glyph(Icon.expand, size = Theme.iconSm, tint = palette.contentTertiary, modifier = Modifier.padding(start = 4.dp))
        }
        AccountMenu(workspace, menu, compact) { menu = false }
    }
}

/**
 * Material 3's top search bar, the phone's home header: one field that opens search, the account's
 * avatar trailing inside it with the status glyph as its badge, as Google's own apps set it.
 */
@Composable
private fun HomeBar(workspace: Workspace) {
    var menu by remember { mutableStateOf(false) }
    val connection = workspace.app.connection
    val session = workspace.app.session
    Surface(
        color = palette.backgroundInset,
        shape = RoundedCornerShape(Theme.radiusPill),
        modifier = Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 8.dp).height(56.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Row(
                Modifier.weight(1f).fillMaxHeight().clickable { workspace.go(Route.Search) }.semantics { role = Role.Button }.padding(start = 16.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Glyph(Icon.search, size = Theme.iconXl, tint = palette.contentSecondary)
                Spacer(Modifier.width(16.dp))
                Text("Search your pages", style = Type.text, color = palette.contentSecondary, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
            Box(Modifier.padding(end = 4.dp)) {
                IconButton(onClick = { menu = true }, modifier = Modifier.size(48.dp).semantics { contentDescription = "${workspace.name}, ${spoken(connection, session)}" }) {
                    Box {
                        Avatar(workspace.name, 32.dp)
                        StatusBadge(connection, Modifier.align(Alignment.BottomEnd).offset(x = 2.dp, y = 2.dp))
                    }
                }
                AccountMenu(workspace, menu, compact = true) { menu = false }
            }
        }
    }
}

/**
 * The account's menu, content-wide and anchored to what opens it: the avatar, the name and one
 * short line of where its writes stand, then Settings and Sign out. Once sync stopped, a tap on
 * that line says why ([Stopped]).
 */
@Composable
private fun AccountMenu(workspace: Workspace, expanded: Boolean, compact: Boolean, close: () -> Unit) {
    val scope = rememberCoroutineScope()
    val connection = workspace.app.connection
    val failure = connection.failure
    var why by remember { mutableStateOf(false) }
    DropdownMenu(
        expanded = expanded,
        onDismissRequest = close,
        shape = RoundedCornerShape(Theme.radiusMedium),
        modifier = Modifier.widthIn(min = 224.dp, max = 296.dp),
    ) {
        val phase = phase(connection)
        Row(
            Modifier.fillMaxWidth()
                .clickable(enabled = failure != null, onClickLabel = "Show why sync stopped") {
                    close()
                    why = true
                }
                .padding(start = 16.dp, end = 12.dp, top = 8.dp, bottom = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Avatar(workspace.name, 40.dp)
            Spacer(Modifier.width(Theme.spaceMd))
            Column(Modifier.weight(1f, fill = false)) {
                Text(workspace.name, style = Type.headline, color = palette.contentPrimary, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Spacer(Modifier.height(2.dp))
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Glyph(phase.icon, size = Theme.iconSm, tint = phase.tone())
                    Spacer(Modifier.width(Theme.spaceXs))
                    Text(
                        spoken(connection, workspace.app.session),
                        style = Type.footnote,
                        color = palette.contentSecondary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f, fill = false),
                    )
                }
            }
            if (failure != null) Glyph(Icon.disclosure, size = Theme.iconMd, tint = palette.contentTertiary, modifier = Modifier.padding(start = Theme.spaceSm))
        }
        HorizontalDivider(color = palette.lineWhisper, modifier = Modifier.padding(vertical = Theme.spaceXs))
        DropdownMenuItem(text = { Text("Settings") }, leadingIcon = { Glyph(Icon.settings) }, onClick = {
            close()
            workspace.go(Route.Settings, replace = !compact)
        })
        DropdownMenuItem(text = { Text("Sign out") }, leadingIcon = { Glyph(Icon.signOut) }, onClick = {
            close()
            scope.launch { workspace.app.signOut() }
        })
    }
    if (why && failure != null) Stopped(failure, connection.unsent) { why = false }
}

/** The phone's compose: a floating action button whose menu makes a page in a space, or a space. */
@Composable
private fun Compose(workspace: Workspace, modifier: Modifier, space: () -> Unit) {
    val scope = rememberCoroutineScope()
    var menu by remember { mutableStateOf(false) }
    Box(modifier.padding(16.dp)) {
        FloatingActionButton(
            onClick = { menu = true },
            containerColor = palette.accentBase,
            contentColor = palette.contentOnAccent,
            shape = RoundedCornerShape(16.dp),
        ) {
            Glyph(Icon.compose, size = Theme.iconXl, description = "New")
        }
        DropdownMenu(expanded = menu, onDismissRequest = { menu = false }, shape = RoundedCornerShape(Theme.radiusSmall)) {
            for (entry in workspace.spaces.results.filter { it.member.role != "viewer" }) {
                DropdownMenuItem(
                    text = { Text("Page in ${workspace.name(entry).ifEmpty { if (entry.space.private) "Private space" else "Untitled space" }}") },
                    leadingIcon = { Glyph(Icon.page) },
                    onClick = {
                        menu = false
                        scope.launch { workspace.createPage(entry.space.id, null, replace = false) }
                    },
                )
            }
            DropdownMenuItem(text = { Text("Space") }, leadingIcon = { Glyph(Icon.space) }, onClick = {
                menu = false
                space()
            })
        }
    }
}

/** Room under the phone's list for the floating action button. */
private val fabRoom = 88.dp

/** One space's header: its kind's glyph, its name, a lock when private, and a new page. */
@Composable
private fun SpaceHeader(workspace: Workspace, entry: SpaceEntry, compact: Boolean) {
    val scope = rememberCoroutineScope()
    val home = entry.space.home
    Row(
        Modifier.fillMaxWidth().padding(top = Theme.spaceLg).clip(RoundedCornerShape(Theme.radiusSmall))
            .clickable(enabled = home != null) { home?.let { workspace.go(Route.Page(it, entry.space.id), replace = !compact) } }
            .height(40.dp).padding(start = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Glyph(
            if (entry.space.private) Icon.locked else Icon.space,
            size = 14.dp,
            tint = if (entry.space.private) palette.statusSealed else palette.contentTertiary,
            modifier = Modifier.padding(end = Theme.spaceXs),
        )
        Text(
            workspace.name(entry).ifEmpty { if (entry.space.private) "Private space" else "Untitled space" },
            style = Type.caption,
            color = palette.contentTertiary,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f),
        )
        if (entry.member.role != "viewer") {
            IconButton(onClick = { scope.launch { workspace.createPage(entry.space.id, null, replace = !compact) } }, modifier = Modifier.size(36.dp)) {
                Glyph(Icon.new, size = Theme.iconMd, tint = palette.contentTertiary, description = "New page")
            }
        }
    }
}

/**
 * A page in its space's tree: indented 16 a level, a chevron that turns as it opens, the page's
 * icon and name. A long press opens its menu: favorite, a subpage, a move, Trash.
 */
@Composable
private fun TreeLine(workspace: Workspace, entry: SpaceEntry, space: SpaceModel, row: TreeRow, selected: Boolean, compact: Boolean) {
    val scope = rememberCoroutineScope()
    val haptics = LocalHapticFeedback.current
    var menu by remember { mutableStateOf(false) }
    val turned by animateFloatAsState(if (row.page in space.collapsed) 0f else 90f, tween(Theme.motionQuick), label = "chevron")
    val editable = entry.member.role != "viewer"
    Box {
        Row(
            Modifier.fillMaxWidth().clip(RoundedCornerShape(Theme.radiusSmall))
                .background(if (selected) palette.backgroundSelected else palette.backgroundPrimary.copy(alpha = 0f))
                .combinedClickable(
                    onClick = { workspace.go(Route.Page(row.page, entry.space.id), replace = !compact) },
                    onLongClick = {
                        haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                        menu = true
                    },
                )
                .height(Theme.layoutTouchAndroid)
                .padding(start = Theme.layoutIndent * row.depth + 4.dp, end = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                Modifier.size(28.dp).clip(RoundedCornerShape(Theme.radiusInline)).clickable(enabled = row.children) { space.toggle(row.page) },
                contentAlignment = Alignment.Center,
            ) {
                if (row.children) Glyph(Icon.disclosure, size = Theme.iconSm, tint = palette.contentTertiary, modifier = Modifier.rotate(turned))
            }
            PageIcon(row.row?.icon)
            Spacer(Modifier.width(10.dp))
            Text(
                row.row?.name?.ifEmpty { "Untitled" } ?: "",
                style = Type.label,
                color = if (row.row?.name.isNullOrEmpty()) palette.contentTertiary else palette.contentPrimary,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        DropdownMenu(expanded = menu, onDismissRequest = { menu = false }, shape = RoundedCornerShape(Theme.radiusSmall)) {
            val pinned = row.page in workspace.pinned
            DropdownMenuItem(text = { Text(if (pinned) "Remove from favorites" else "Add to favorites") }, leadingIcon = { Glyph(if (pinned) Icon.favorited else Icon.favorite) }, onClick = {
                menu = false
                scope.launch { workspace.pin(row.page) }
            })
            if (editable) {
                DropdownMenuItem(text = { Text("New subpage") }, leadingIcon = { Glyph(Icon.new) }, onClick = {
                    menu = false
                    space.collapsed.remove(row.page)
                    scope.launch { workspace.createPage(entry.space.id, row.page, replace = !compact) }
                })
                val tree = space.tree(entry)
                for ((step, label) in listOf(PageTree.Step.Up to "Move up", PageTree.Step.Down to "Move down", PageTree.Step.In to "Move into the page above", PageTree.Step.Out to "Move out")) {
                    if (tree.moved(row.page, step) == null) continue
                    DropdownMenuItem(text = { Text(label) }, leadingIcon = { Glyph(Icon.drag) }, onClick = {
                        menu = false
                        scope.launch { workspace.move(entry.space.id, row.page, step) }
                    })
                }
                DropdownMenuItem(text = { Text("Move to Trash", color = palette.contentError) }, leadingIcon = { Glyph(Icon.trash, tint = palette.contentError) }, onClick = {
                    menu = false
                    scope.launch { workspace.trashPage(row.page) }
                })
            }
        }
    }
}

/** A page as Favorites and Recent list it. */
@Composable
private fun PageLine(page: PageRow, depth: Int, selected: Boolean, open: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(Theme.radiusSmall))
            .background(if (selected) palette.backgroundSelected else palette.backgroundPrimary.copy(alpha = 0f))
            .clickable(onClick = open).height(Theme.layoutTouchAndroid).padding(start = Theme.layoutIndent * depth + 12.dp, end = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        PageIcon(page.icon)
        Spacer(Modifier.width(10.dp))
        Text(page.name.ifEmpty { "Untitled" }, style = Type.label, color = palette.contentPrimary, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

/** A plain row of the sidebar: Trash, Settings, a new space. */
@Composable
private fun Line(icon: Icon, label: String, selected: Boolean = false, tint: androidx.compose.ui.graphics.Color = palette.contentSecondary, indent: Dp = 12.dp, run: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(Theme.radiusSmall))
            .background(if (selected) palette.backgroundSelected else palette.backgroundPrimary.copy(alpha = 0f))
            .clickable(onClick = run).height(Theme.layoutTouchAndroid).padding(start = indent, end = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.Start,
    ) {
        Glyph(icon, size = Theme.iconMd, tint = tint)
        Spacer(Modifier.width(10.dp))
        Text(label, style = Type.label, color = palette.contentPrimary)
    }
}

/** A new space: its name and whether it is shared or private (end-to-end encrypted). */
@Composable
private fun NewSpace(workspace: Workspace, close: () -> Unit, create: (Boolean, String) -> Unit) {
    var title by remember { mutableStateOf("") }
    var private by remember { mutableStateOf(false) }
    AlertDialog(
        onDismissRequest = close,
        title = { Text("New space", style = Type.title) },
        text = {
            Column {
                OutlinedTextField(value = title, onValueChange = { title = it }, label = { Text("Name") }, singleLine = true, modifier = Modifier.fillMaxWidth())
                Spacer(Modifier.height(Theme.spaceLg))
                SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
                    SegmentedButton(selected = !private, onClick = { private = false }, shape = SegmentedButtonDefaults.itemShape(0, 2), icon = { Glyph(Icon.shared, size = Theme.iconMd) }) { Text("Shared") }
                    SegmentedButton(selected = private, onClick = { private = true }, shape = SegmentedButtonDefaults.itemShape(1, 2), icon = { Glyph(Icon.locked, size = Theme.iconMd) }) { Text("Private") }
                }
                Spacer(Modifier.height(Theme.spaceMd))
                Text(
                    if (private) "End-to-end encrypted: only its members’ devices can read its pages." else "Members see each other’s edits live.",
                    style = Type.footnote,
                    color = palette.contentSecondary,
                )
            }
        },
        confirmButton = { TextButton(onClick = { create(private, title.trim()) }, enabled = title.isNotBlank() && !workspace.creating) { Text("Create") } },
        dismissButton = { TextButton(onClick = close) { Text("Cancel") } },
    )
}
