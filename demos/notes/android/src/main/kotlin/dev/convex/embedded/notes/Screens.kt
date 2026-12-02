package dev.convex.embedded.notes

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.IconButton
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SearchBar
import androidx.compose.material3.SearchBarDefaults
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch

/** A screen's header on a wide canvas: its title in heading 2, at the column's start. */
@Composable
private fun Header(workspace: Workspace, title: String, wide: Boolean) {
    if (wide) {
        Text(
            title,
            style = Type.heading2,
            color = palette.contentPrimary,
            modifier = Modifier.windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Top)).padding(start = Theme.spaceXxxl, top = Theme.spaceXxxl, bottom = Theme.spaceLg),
        )
    } else {
        Bar(workspace, title)
    }
}

/**
 * Search (§8.2): the M3 search bar over every space, results grouped *Pages* and *In pages*, a
 * block hit's line with its match on `background.selected`.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SearchScreen(workspace: Workspace, wide: Boolean) {
    val search = workspace.search ?: return
    Column(Modifier.fillMaxSize().windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Top + WindowInsetsSides.Horizontal))) {
        SearchBar(
            inputField = {
                SearchBarDefaults.InputField(
                    query = search.query,
                    onQueryChange = search::type,
                    onSearch = {},
                    expanded = true,
                    onExpandedChange = { if (!it) workspace.back() },
                    placeholder = { Text("Search pages and text", style = Type.body) },
                    leadingIcon = {
                        IconButton(onClick = workspace::back) { Glyph(Icon.back, description = "Back", tint = palette.contentPrimary) }
                    },
                    trailingIcon = {
                        if (search.query.isNotEmpty()) IconButton(onClick = { search.type("") }) { Glyph(Icon.close, description = "Clear", tint = palette.contentSecondary) }
                    },
                )
            },
            expanded = true,
            onExpandedChange = { if (!it) workspace.back() },
            colors = SearchBarDefaults.colors(containerColor = palette.backgroundPrimary, dividerColor = palette.lineWhisper),
            windowInsets = WindowInsets(0),
        ) {
            Results(workspace, search, wide)
        }
    }
}

@Composable
private fun Results(workspace: Workspace, search: SearchModel, wide: Boolean) {
    val pages = search.pages
    val texts = search.texts
    when {
        search.query.isBlank() -> Empty(Icon.search, "Search your spaces", "Find a page by its title, or any word written in it.")
        search.loading -> Waiting()
        pages.isEmpty() && texts.isEmpty() -> Empty(Icon.search, "No results", "Nothing on this device matches “${search.query.trim()}”.")
        else -> LazyColumn(Modifier.fillMaxSize().padding(horizontal = 8.dp)) {
            if (pages.isNotEmpty()) {
                item(key = "pages") { Section("Pages") }
                items(pages, key = { "p:" + it.page.id }) { found ->
                    Hit(icon = { PageIcon(found.page.icon) }, title = found.page.name.ifEmpty { "Untitled" }, line = workspace.entry(found.space)?.let(workspace::name)) {
                        workspace.go(Route.Page(found.page.id, found.space), replace = wide)
                    }
                }
            }
            if (texts.isNotEmpty()) {
                item(key = "texts") { Section("In pages") }
                items(texts, key = { "t:" + it.hit.id }) { found ->
                    val snippet = found.snippet
                    val line = buildAnnotatedString {
                        append(snippet.text.substring(0, snippet.from))
                        withStyle(SpanStyle(background = palette.backgroundSelected, color = palette.contentPrimary)) { append(snippet.text.substring(snippet.from, snippet.to)) }
                        append(snippet.text.substring(snippet.to))
                    }
                    Row(
                        Modifier.fillMaxWidth().clip(RoundedCornerShape(Theme.radiusSmall)).clickable { workspace.go(Route.Page(found.hit.page, found.space), replace = wide) }.padding(horizontal = 12.dp, vertical = 10.dp),
                    ) {
                        Glyph(Icon.text, size = Theme.iconMd, tint = palette.contentTertiary, modifier = Modifier.padding(top = 2.dp))
                        Spacer(Modifier.width(12.dp))
                        Column {
                            Text(search.title(found).ifEmpty { "Untitled" }, style = Type.label, color = palette.contentPrimary)
                            Text(line, style = Type.footnote, color = palette.contentSecondary, maxLines = 2, overflow = TextOverflow.Ellipsis)
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun Hit(icon: @Composable () -> Unit, title: String, line: String?, open: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(Theme.radiusSmall)).clickable(onClick = open).height(56.dp).padding(horizontal = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        icon()
        Spacer(Modifier.width(12.dp))
        Column {
            Text(title, style = Type.label, color = palette.contentPrimary, maxLines = 1, overflow = TextOverflow.Ellipsis)
            line?.takeIf { it.isNotEmpty() }?.let { Text(it, style = Type.caption, color = palette.contentTertiary, maxLines = 1) }
        }
    }
}

/** Trash (§8.2): each trashed page with its space and when; Restore, and Delete forever, confirmed. */
@Composable
fun TrashScreen(workspace: Workspace, wide: Boolean) {
    val trash = workspace.trash ?: return
    val scope = rememberCoroutineScope()
    var purging by remember { mutableStateOf<PageRow?>(null) }
    Column(Modifier.fillMaxSize()) {
        Header(workspace, "Trash", wide)
        Box(Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.TopCenter) {
            when {
                trash.loading -> Waiting()
                trash.rows.isEmpty() -> Empty(Icon.trash, "Trash is empty", "Pages you move to Trash stay here for 30 days, then are deleted for good.")
                else -> LazyColumn(Modifier.widthIn(max = Theme.layoutColumn).fillMaxSize().padding(horizontal = if (wide) Theme.spaceXxl else 8.dp)) {
                    items(trash.rows, key = { it.second.id }) { (entry, page) ->
                        Row(Modifier.fillMaxWidth().height(64.dp).padding(horizontal = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                            PageIcon(page.icon)
                            Spacer(Modifier.width(12.dp))
                            Column(Modifier.weight(1f)) {
                                Text(page.name.ifEmpty { "Untitled" }, style = Type.label, color = palette.contentPrimary, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                Text("${workspace.name(entry).ifEmpty { "Untitled space" }} · ${page.trashedAt?.let(::relative).orEmpty()}", style = Type.caption, color = palette.contentTertiary, maxLines = 1)
                            }
                            TextButton(onClick = { scope.launch { workspace.restore(page.id) } }) {
                                Glyph(Icon.restore, size = Theme.iconMd)
                                Spacer(Modifier.width(4.dp))
                                Text("Restore")
                            }
                            IconButton(onClick = { purging = page }) { Glyph(Icon.trash, tint = palette.contentError, description = "Delete forever") }
                        }
                        HorizontalDivider(color = palette.lineWhisper)
                    }
                }
            }
        }
    }
    purging?.let { page ->
        AlertDialog(
            onDismissRequest = { purging = null },
            title = { Text("Delete forever?", style = Type.title) },
            text = { Text("“${page.name.ifEmpty { "Untitled" }}” and everything in it is deleted on every device. This can’t be undone.", style = Type.body) },
            confirmButton = {
                TextButton(onClick = {
                    purging = null
                    scope.launch { workspace.purge(page.id) }
                }) { Text("Delete forever", color = palette.contentError) }
            },
            dismissButton = { TextButton(onClick = { purging = null }) { Text("Cancel") } },
        )
    }
}

/**
 * Settings (§8.2 Devices): this account's devices from `keys.devices`, removing one, adding one by
 * its request or the link code, and the recovery code shown once until it is typed back.
 */
@Composable
fun SettingsScreen(workspace: Workspace, wide: Boolean) {
    val scope = rememberCoroutineScope()
    var adding by remember { mutableStateOf(false) }
    var removing by remember { mutableStateOf<DeviceRow?>(null) }
    var confirming by remember { mutableStateOf(false) }
    val keys = workspace.keys.value
    Column(Modifier.fillMaxSize()) {
        Header(workspace, "Settings", wide)
        LazyColumn(Modifier.fillMaxSize().padding(horizontal = if (wide) Theme.spaceXxl else 8.dp).widthIn(max = Theme.layoutColumn)) {
            item { Section("Account") }
            item {
                Row(Modifier.fillMaxWidth().height(64.dp).padding(horizontal = 12.dp), verticalAlignment = Alignment.CenterVertically) {
                    Avatar(workspace.name, 36.dp)
                    Spacer(Modifier.width(12.dp))
                    Column(Modifier.weight(1f)) {
                        Text(workspace.name, style = Type.headline, color = palette.contentPrimary)
                        Text("Signed in on this device", style = Type.footnote, color = palette.contentSecondary)
                    }
                    TextButton(onClick = { scope.launch { workspace.app.signOut() } }) { Text("Sign out") }
                }
            }
            item { Section("Devices") }
            when (val state = workspace.devices.state) {
                Live.State.Loading -> item { Box(Modifier.fillMaxWidth().height(96.dp)) { Waiting() } }
                is Live.State.Failed -> item {
                    Note(
                        if (state.code == dev.convex.android.EmbeddedErrorCode.PENDING) {
                            "Your devices show here once this device reaches the deployment."
                        } else {
                            state.message
                        },
                    )
                }
                is Live.State.Ready -> items(state.value, key = { it.device }) { device ->
                    Row(Modifier.fillMaxWidth().height(Theme.layoutTouchAndroid + 8.dp).padding(horizontal = 12.dp), verticalAlignment = Alignment.CenterVertically) {
                        Glyph(Icon.devices, size = Theme.iconLg, tint = palette.contentSecondary)
                        Spacer(Modifier.width(12.dp))
                        Text(device.name, style = Type.label, color = palette.contentPrimary, modifier = Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis)
                        if (device.current) {
                            Text("This device", style = Type.caption, color = palette.contentTertiary)
                        } else {
                            var menu by remember { mutableStateOf(false) }
                            Box {
                                IconButton(onClick = { menu = true }) { Glyph(Icon.more, tint = palette.contentSecondary, description = "More") }
                                DropdownMenu(expanded = menu, onDismissRequest = { menu = false }, shape = RoundedCornerShape(Theme.radiusSmall)) {
                                    DropdownMenuItem(text = { Text("Remove", color = palette.contentError) }, leadingIcon = { Glyph(Icon.trash, tint = palette.contentError) }, onClick = {
                                        menu = false
                                        removing = device
                                    })
                                }
                            }
                        }
                    }
                }
            }
            item {
                Row(
                    Modifier.fillMaxWidth().clip(RoundedCornerShape(Theme.radiusSmall)).clickable(enabled = keys?.link != null) { adding = true }
                        .height(Theme.layoutTouchAndroid).padding(horizontal = 12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Glyph(Icon.new, size = Theme.iconLg, tint = if (keys?.link != null) palette.accentBase else palette.contentDisabled)
                    Spacer(Modifier.width(12.dp))
                    Text("Add a device", style = Type.label, color = if (keys?.link != null) palette.accentBase else palette.contentDisabled)
                }
            }
            if (keys?.locked == true) {
                item { Note("This device is locked: add it from a device you already use to read private spaces.") }
                item {
                    TextButton(onClick = { workspace.go(Route.Locked) }, modifier = Modifier.padding(start = 4.dp)) { Text("Unlock this device") }
                }
            }
            keys?.recovery?.let { recovery ->
                item { Section("Recovery code") }
                item {
                    Column(Modifier.padding(horizontal = 12.dp)) {
                        Text("Write this down and keep it safe. It unlocks your private spaces if you lose every device. It shows until you type it back.", style = Type.body, color = palette.contentSecondary)
                        Spacer(Modifier.height(Theme.spaceMd))
                        Surface(color = palette.backgroundInset, shape = RoundedCornerShape(Theme.radiusSmall)) {
                            Text(codeGroups(recovery), style = Type.mono, color = palette.contentPrimary, modifier = Modifier.padding(horizontal = Theme.spaceLg, vertical = Theme.spaceMd))
                        }
                        Spacer(Modifier.height(Theme.spaceMd))
                        Primary("I wrote it down", { confirming = true })
                    }
                }
            }
            keys?.fingerprint?.let { fingerprint ->
                item { Section("Your fingerprint") }
                item {
                    Text(grouped(fingerprint, 5, " "), style = Type.mono, color = palette.contentSecondary, modifier = Modifier.padding(horizontal = 12.dp))
                }
            }
            item {
                Section("About")
                Note("Notes keeps every page on this device and syncs when it can. Private spaces are end-to-end encrypted.")
                Spacer(Modifier.height(48.dp))
            }
        }
    }
    if (adding) keys?.link?.let { link -> AddDevice(link, close = { adding = false }) }
    removing?.let { device ->
        AlertDialog(
            onDismissRequest = { removing = null },
            title = { Text("Remove ${device.name}?", style = Type.title) },
            text = { Text("It can no longer read private spaces until it is added again.", style = Type.body) },
            confirmButton = {
                TextButton(onClick = {
                    removing = null
                    scope.launch { workspace.removeDevice(device.device) }
                }) { Text("Remove", color = palette.contentError) }
            },
            dismissButton = { TextButton(onClick = { removing = null }) { Text("Cancel") } },
        )
    }
    if (confirming) {
        CodeDialog(title = "Type your recovery code", hint = "Type it back to confirm you wrote it down.", close = { confirming = false }) { text ->
            scope.launch { if (workspace.unlock(text)) confirming = false }
        }
    }
}

@Composable
private fun Note(text: String) {
    Text(text, style = Type.footnote, color = palette.contentSecondary, modifier = Modifier.padding(horizontal = 12.dp, vertical = 6.dp))
}

/** A link or recovery code in its four groups (7, 7, 6, 6), as `lib/devices.ts` writes it. */
fun codeGroups(code: String): String {
    val bare = code.filter { !it.isWhitespace() && it != '-' }.uppercase()
    if (bare.length != 26) return code
    return listOf(bare.substring(0, 7), bare.substring(7, 14), bare.substring(14, 20), bare.substring(20)).joinToString("-")
}

/**
 * Add a device (§8.2 Devices): the account's link code as a QR at 224, the code under it in mono,
 * Copy, and one line. The new device, signed in and locked, scans it; or this device scans the
 * new one's request (the tap-approval design), the one scanner deciding what the text is.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun AddDevice(link: String, close: () -> Unit) {
    val clipboard = LocalClipboardManager.current
    ModalBottomSheet(onDismissRequest = close, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true), containerColor = palette.backgroundPrimary) {
        Column(Modifier.fillMaxWidth().padding(horizontal = Theme.spaceXxl).padding(bottom = Theme.spaceXxxl), horizontalAlignment = Alignment.CenterHorizontally) {
            Text("Add a device", style = Type.title, color = palette.contentPrimary)
            Spacer(Modifier.height(Theme.spaceLg))
            Qr(link)
            Spacer(Modifier.height(Theme.spaceMd))
            Text(codeGroups(link), style = Type.mono, color = palette.contentPrimary)
            TextButton(onClick = { clipboard.setText(AnnotatedString(codeGroups(link))) }) {
                Glyph(Icon.copy, size = Theme.iconMd)
                Spacer(Modifier.width(6.dp))
                Text("Copy")
            }
            Text("On your new device, sign in and scan this.", style = Type.body, color = palette.contentSecondary, textAlign = TextAlign.Center)
        }
    }
}

/**
 * Share (§8.2): invite by name with a role, the members with their roles; in a private space each
 * member is Verified or offers Verify, which opens the Verify card.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ShareSheet(workspace: Workspace, space: String, close: () -> Unit) {
    val scope = rememberCoroutineScope()
    val entry = workspace.entry(space)
    val members = remember(space) { workspace.client.pages<MemberRow>(workspace.scope, "members:list", mapOf("space" to space), 64.0) { it.id }.whole() }
    androidx.compose.runtime.DisposableEffect(members) { onDispose { members.close() } }
    var name by remember { mutableStateOf("") }
    var role by remember { mutableStateOf("editor") }
    var verifying by remember { mutableStateOf(false) }
    val owner = entry?.member?.role == "owner"
    val private = entry?.space?.private == true
    val unverified = workspace.keys.value?.unverified?.toSet() ?: emptySet()
    ModalBottomSheet(onDismissRequest = close, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true), containerColor = palette.backgroundPrimary) {
        Column(Modifier.fillMaxWidth().padding(horizontal = Theme.spaceXxl).padding(bottom = Theme.spaceXxl)) {
            Text("Share “${entry?.let(workspace::name)?.ifEmpty { null } ?: "this space"}”", style = Type.title, color = palette.contentPrimary)
            Spacer(Modifier.height(Theme.spaceLg))
            if (verifying) {
                Verify(workspace) { verifying = false }
                return@Column
            }
            if (owner) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    OutlinedTextField(value = name, onValueChange = { name = it }, placeholder = { Text("Invite by name") }, singleLine = true, modifier = Modifier.weight(1f))
                    Spacer(Modifier.width(8.dp))
                    RoleMenu(role, enabled = true) { role = it }
                }
                Spacer(Modifier.height(Theme.spaceSm))
                Primary("Invite", {
                    val invited = name.trim()
                    name = ""
                    scope.launch { workspace.run("members:create", mapOf("space" to space, "name" to invited, "role" to role)) }
                }, enabled = name.isNotBlank(), icon = Icon.invite)
                Spacer(Modifier.height(Theme.spaceLg))
            }
            Section("Members")
            if (members.status == Pages.Status.LoadingFirstPage) Box(Modifier.fillMaxWidth().height(96.dp)) { Waiting() }
            for (member in members.results) {
                val you = member.user == workspace.user
                Row(Modifier.fillMaxWidth().height(56.dp), verticalAlignment = Alignment.CenterVertically) {
                    Avatar(member.name, 28.dp)
                    Spacer(Modifier.width(12.dp))
                    Text(member.name, style = Type.label, color = palette.contentPrimary, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
                    if (you) {
                        Surface(color = palette.backgroundTertiary, shape = RoundedCornerShape(Theme.radiusPill), modifier = Modifier.padding(start = 6.dp)) {
                            Text("you", style = Type.caption, color = palette.contentSecondary, modifier = Modifier.padding(horizontal = 6.dp, vertical = 1.dp))
                        }
                    }
                    Spacer(Modifier.weight(1f))
                    if (private && !you) {
                        if (member.user in unverified) {
                            TextButton(onClick = { verifying = true }) { Text("Verify") }
                        } else {
                            Glyph(Icon.verified, size = Theme.iconMd, tint = palette.statusSynced, modifier = Modifier.padding(end = 4.dp))
                            Text("Verified", style = Type.caption, color = palette.statusSynced, modifier = Modifier.padding(end = 8.dp))
                        }
                    }
                    RoleMenu(member.role, enabled = owner && !you, remove = if (owner && !you) ({ scope.launch { workspace.run("members:remove", mapOf("id" to member.id)) } }) else null) { next ->
                        scope.launch { workspace.run("members:update", mapOf("id" to member.id, "role" to next)) }
                    }
                }
            }
            if (private) {
                Spacer(Modifier.height(Theme.spaceMd))
                Text(
                    "This space is end-to-end encrypted. Invite someone after checking their code in person: each of you scans the other’s.",
                    style = Type.footnote,
                    color = palette.contentTertiary,
                )
                TextButton(onClick = { verifying = true }, modifier = Modifier.padding(top = 4.dp)) {
                    Glyph(Icon.showCode, size = Theme.iconMd)
                    Spacer(Modifier.width(6.dp))
                    Text("Show my code")
                }
            }
        }
    }
}

@Composable
private fun RoleMenu(role: String, enabled: Boolean, remove: (() -> Unit)? = null, change: (String) -> Unit) {
    var open by remember { mutableStateOf(false) }
    Box {
        TextButton(onClick = { open = true }, enabled = enabled) {
            Text(role.replaceFirstChar { it.uppercase() }, style = Type.label, color = if (enabled) palette.contentPrimary else palette.contentSecondary)
            if (enabled) Glyph(Icon.expand, size = Theme.iconSm, tint = palette.contentTertiary)
        }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }, shape = RoundedCornerShape(Theme.radiusSmall)) {
            for ((value, line) in ROLES) {
                DropdownMenuItem(
                    text = {
                        Column {
                            Text(value.replaceFirstChar { it.uppercase() }, style = Type.label)
                            Text(line, style = Type.caption, color = palette.contentTertiary)
                        }
                    },
                    trailingIcon = { if (value == role) Glyph(Icon.check, size = Theme.iconMd, tint = palette.accentBase) },
                    onClick = {
                        open = false
                        if (value != role) change(value)
                    },
                )
            }
            remove?.let {
                HorizontalDivider(color = palette.lineWhisper)
                DropdownMenuItem(text = { Text("Remove", color = palette.contentError) }, onClick = {
                    open = false
                    it()
                })
            }
        }
    }
}

/**
 * The Verify card: *My code*, this device's fingerprint as a QR at 224 with its 40 digits under
 * it in groups of five; *Scan*, the other person's, read by `keys.unlock`, which pins it.
 */
@Composable
private fun Verify(workspace: Workspace, done: () -> Unit) {
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    var scanning by remember { mutableStateOf(false) }
    val fingerprint = workspace.keys.value?.fingerprint
    Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally) {
        SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
            SegmentedButton(selected = !scanning, onClick = { scanning = false }, shape = SegmentedButtonDefaults.itemShape(0, 2), icon = { Glyph(Icon.showCode, size = Theme.iconMd) }) { Text("My code") }
            SegmentedButton(selected = scanning, onClick = { scanning = true }, shape = SegmentedButtonDefaults.itemShape(1, 2), icon = { Glyph(Icon.scanCode, size = Theme.iconMd) }) { Text("Scan") }
        }
        Spacer(Modifier.height(Theme.spaceXl))
        if (!scanning) {
            if (fingerprint == null) {
                SealedRow(locked = workspace.locked)
            } else {
                Qr(fingerprint)
                Spacer(Modifier.height(Theme.spaceMd))
                Text(
                    grouped(fingerprint, 5, " ").chunked(24).joinToString("\n") { it.trim() },
                    style = Type.mono,
                    color = palette.contentPrimary,
                    textAlign = TextAlign.Center,
                )
                Spacer(Modifier.height(Theme.spaceMd))
                Text("Ask them to scan this, then scan theirs.", style = Type.footnote, color = palette.contentSecondary)
            }
        } else {
            Glyph(Icon.scanCode, size = 48.dp, tint = palette.accentBase)
            Spacer(Modifier.height(Theme.spaceMd))
            Text("Scan the code on their device.", style = Type.body, color = palette.contentSecondary)
            Spacer(Modifier.height(Theme.spaceLg))
            Primary("Scan code", {
                scan(context, { text -> scope.launch { if (workspace.unlock(text)) done() } }) { workspace.notice = Notice(it) }
            }, icon = Icon.scanCode)
        }
        Spacer(Modifier.height(Theme.spaceLg))
        OutlinedButton(onClick = done, shape = RoundedCornerShape(Theme.radiusSmall)) { Text("Done") }
    }
}

private val ROLES = listOf(
    "owner" to "Can edit and manage members",
    "editor" to "Can edit pages",
    "viewer" to "Can read pages",
)
