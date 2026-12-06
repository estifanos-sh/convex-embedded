package dev.convex.embedded.notes

import android.os.Build
import androidx.biometric.AuthenticationRequest
import androidx.biometric.AuthenticationRequest.Companion.biometricRequest
import androidx.biometric.AuthenticationRequest.Companion.credentialRequest
import androidx.biometric.AuthenticationResult
import androidx.biometric.BiometricManager
import androidx.biometric.compose.rememberAuthenticationLauncher
import androidx.compose.foundation.clickable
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
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SearchBar
import androidx.compose.material3.SearchBarDefaults
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TextField
import androidx.compose.material3.SheetValue
import androidx.compose.material3.rememberBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import kotlinx.coroutines.launch

/** A list item on the screen's own paper. */
@Composable
private fun items() = ListItemDefaults.colors(containerColor = MaterialTheme.colorScheme.surface)

/**
 * Search: Material's search bar over every space, results as list items, pages first and then
 * the lines inside pages, the matched words in medium weight.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SearchScreen(workspace: Workspace) {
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
                    placeholder = { Text("Search your pages") },
                    leadingIcon = { IconButton(onClick = workspace::back) { Glyph(Icon.back, description = "Back") } },
                    trailingIcon = {
                        if (search.query.isNotEmpty()) IconButton(onClick = { search.type("") }) { Glyph(Icon.close, description = "Clear") }
                    },
                )
            },
            expanded = true,
            onExpandedChange = { if (!it) workspace.back() },
            colors = SearchBarDefaults.colors(containerColor = MaterialTheme.colorScheme.surface, dividerColor = MaterialTheme.colorScheme.outlineVariant),
            windowInsets = WindowInsets(0),
        ) {
            Results(workspace, search)
        }
    }
}

@Composable
private fun Results(workspace: Workspace, search: SearchModel) {
    val pages = search.pages
    val texts = search.texts
    when {
        search.query.isBlank() -> Empty("Search every space", "Find a page by its title, or by any word written in it.")
        search.loading -> Waiting()
        pages.isEmpty() && texts.isEmpty() -> Empty("Nothing matches “${search.query.trim()}”", "Check the spelling, or try fewer words.")
        else -> LazyColumn(Modifier.fillMaxSize()) {
            if (pages.isNotEmpty()) {
                item(key = "pages") { Subheader("Pages") }
                items(pages, key = { "p:" + it.page.id }) { found ->
                    ListItem(
                        content = { Text(found.page.name.ifEmpty { "Untitled" }, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                        supportingContent = workspace.entry(found.space)?.let(workspace::name)?.takeIf { it.isNotEmpty() }?.let { { Text(it) } },
                        colors = items(),
                        modifier = Modifier.clickable { workspace.go(Route.Page(found.page.id, found.space)) },
                    )
                }
            }
            if (texts.isNotEmpty()) {
                item(key = "texts") { Subheader("Inside pages") }
                items(texts, key = { "t:" + it.hit.id }) { found ->
                    val snippet = found.snippet
                    val line = buildAnnotatedString {
                        append(snippet.text.substring(0, snippet.from))
                        withStyle(SpanStyle(fontWeight = FontWeight.Medium, color = MaterialTheme.colorScheme.onSurface)) { append(snippet.text.substring(snippet.from, snippet.to)) }
                        append(snippet.text.substring(snippet.to))
                    }
                    ListItem(
                        content = { Text(search.title(found).ifEmpty { "Untitled" }, maxLines = 1) },
                        supportingContent = { Text(line, maxLines = 2, overflow = TextOverflow.Ellipsis) },
                        colors = items(),
                        modifier = Modifier.clickable { workspace.go(Route.Page(found.hit.page, found.space)) },
                    )
                }
            }
        }
    }
}

/** Trash: each trashed page with its space and when it went; Restore, and Delete forever, confirmed. */
@Composable
fun TrashScreen(workspace: Workspace) {
    val trash = workspace.trash ?: return
    val scope = rememberCoroutineScope()
    var purging by remember { mutableStateOf<PageRow?>(null) }
    Scaffold(containerColor = MaterialTheme.colorScheme.surface, contentWindowInsets = WindowInsets(0), topBar = { Bar(navigation = { Back(workspace) }) }) { padding ->
        LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(top = padding.calculateTopPadding(), bottom = 48.dp)) {
            item(key = "title") { LargeTitle("Trash", "Pages stay here for 30 days, then they’re deleted for good.") }
            when {
                trash.loading || workspace.spaces.status == Pages.Status.LoadingFirstPage -> item(key = "loading") { Box(Modifier.fillMaxWidth().height(96.dp)) { Waiting() } }
                trash.rows.isEmpty() -> item(key = "empty") { Empty("Trash is empty", "Pages you move to Trash wait here until you restore them.") }
                else -> items(trash.rows, key = { it.second.id }) { (entry, page) ->
                    var menu by remember { mutableStateOf(false) }
                    val from = workspace.name(entry).ifEmpty { "Untitled space" }
                    ListItem(
                        content = { Text(page.name.ifEmpty { "Untitled" }, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                        supportingContent = { Text("From $from, ${page.trashedAt?.let(::relative)?.replaceFirstChar { it.lowercase() }.orEmpty()}", maxLines = 1) },
                        trailingContent = {
                            Row(verticalAlignment = Alignment.CenterVertically) {
                                TextButton(onClick = { scope.launch { workspace.restore(page.id) } }) { Text("Restore") }
                                Box {
                                    IconButton(onClick = { menu = true }) { Glyph(Icon.more, description = "More") }
                                    DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                                        DropdownMenuItem(text = { Text("Delete forever") }, onClick = {
                                            menu = false
                                            purging = page
                                        })
                                    }
                                }
                            }
                        },
                        colors = items(),
                    )
                }
            }
        }
    }
    purging?.let { page ->
        AlertDialog(
            onDismissRequest = { purging = null },
            title = { Text("Delete forever?") },
            text = { Text("${page.name.ifEmpty { "Untitled" }} and its subpages are deleted on every device. This can’t be undone.") },
            confirmButton = {
                TextButton(onClick = {
                    purging = null
                    scope.launch { workspace.purge(page.id) }
                }) { Text("Delete forever", color = MaterialTheme.colorScheme.error) }
            },
            dismissButton = { TextButton(onClick = { purging = null }) { Text("Cancel") } },
        )
    }
}

/**
 * Devices: every device of this account under its mark, this one first with where its edits
 * stand; then adding a device and the recovery code. Another device's state, nearby or carrying
 * edits, is not observable, so its row says only its name.
 */
@Composable
fun DevicesScreen(workspace: Workspace) {
    val scope = rememberCoroutineScope()
    var recovering by remember { mutableStateOf(false) }
    var removing by remember { mutableStateOf<DeviceRow?>(null) }
    val app = workspace.app
    val keys = workspace.keys.value
    Scaffold(containerColor = MaterialTheme.colorScheme.surface, contentWindowInsets = WindowInsets(0), topBar = { Bar(navigation = { Back(workspace) }) }) { padding ->
        LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(top = padding.calculateTopPadding(), bottom = 48.dp)) {
            item(key = "title") { LargeTitle("Devices", standing(app.connection, app.session)) }
            when (val state = workspace.devices.state) {
                Live.State.Loading -> item(key = "loading") { Box(Modifier.fillMaxWidth().height(96.dp)) { Waiting() } }
                is Live.State.Failed -> item(key = "failed") {
                    Empty(
                        "Your devices didn’t load",
                        if (state.code == dev.convex.android.EmbeddedErrorCode.PENDING) "They show here once this phone is back online." else state.message,
                    )
                }
                is Live.State.Ready -> items(state.value.sortedWith(compareBy<DeviceRow>({ !it.current }, { it.name.lowercase() })), key = { it.device }) { device ->
                    var menu by remember { mutableStateOf(false) }
                    ListItem(
                        content = { Text(if (device.current) "This phone" else device.name.ifEmpty { "A device with no name yet" }) },
                        supportingContent = if (device.current) {
                            { Text(if (app.connection.unsent > 0) "${counted(app.connection.unsent, "edit")} waiting to reach your notes" else "Up to date") }
                        } else {
                            null
                        },
                        leadingContent = { DeviceMark(device.device, 32.dp) },
                        trailingContent = if (device.current) {
                            null
                        } else {
                            {
                                Box {
                                    IconButton(onClick = { menu = true }) { Glyph(Icon.more, description = "More") }
                                    DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                                        DropdownMenuItem(text = { Text("Remove") }, onClick = {
                                            menu = false
                                            removing = device
                                        })
                                    }
                                }
                            }
                        },
                        colors = items(),
                    )
                }
            }
            item(key = "actions") {
                HorizontalDivider(Modifier.padding(horizontal = 16.dp, vertical = 8.dp), color = MaterialTheme.colorScheme.outlineVariant)
                if (keys?.locked == true) {
                    ListItem(content = { Text("Add this phone") }, colors = items(), modifier = Modifier.clickable { workspace.go(Route.Locked) })
                } else {
                    ListItem(content = { Text("Add a device") }, colors = items(), modifier = Modifier.clickable(enabled = keys != null) { workspace.adding = true })
                }
                ListItem(
                    content = { Text("Recovery code") },
                    supportingContent = keys?.let {
                        { Text(if (it.recovery != null) "Write it down. It adds a device when you have no other." else "Written down and checked") }
                    },
                    colors = items(),
                    modifier = Modifier.clickable(enabled = keys?.recovery != null) { recovering = true },
                )
                Text(
                    "A device can read your sealed pages only after one of these adds it.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(horizontal = 16.dp, vertical = 12.dp),
                )
            }
        }
    }
    if (workspace.adding) AddDeviceSheet(workspace) { workspace.adding = false }
    if (recovering) keys?.recovery?.let { RecoveryDialog(workspace, it) { recovering = false } }
    removing?.let { device ->
        AlertDialog(
            onDismissRequest = { removing = null },
            title = { Text("Remove ${device.name.ifEmpty { "this device" }}?") },
            text = { Text("It can no longer open your sealed pages. Add it again to give them back.") },
            confirmButton = {
                TextButton(onClick = {
                    removing = null
                    scope.launch { workspace.removeDevice(device.device) }
                }) { Text("Remove", color = MaterialTheme.colorScheme.error) }
            },
            dismissButton = { TextButton(onClick = { removing = null }) { Text("Cancel") } },
        )
    }
}

/** The recovery code, shown until it is typed back: then this phone knows it was written down. */
@Composable
private fun RecoveryDialog(workspace: Workspace, recovery: String, close: () -> Unit) {
    val scope = rememberCoroutineScope()
    var confirming by remember { mutableStateOf(false) }
    if (confirming) {
        CodeDialog(title = "Type your recovery code", hint = "Type it back from where you wrote it, so you know it’s right.", action = "Check", close = { confirming = false }) { text ->
            scope.launch {
                if (workspace.unlock(text)) {
                    confirming = false
                    close()
                }
            }
        }
        return
    }
    AlertDialog(
        onDismissRequest = close,
        title = { Text("Your recovery code") },
        text = {
            Column {
                Text(
                    "Write this down and keep it somewhere safe. If you lose every device, it adds a new one.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Spacer(Modifier.height(16.dp))
                Text(codeGroups(recovery), style = MaterialTheme.typography.titleLarge.copy(fontFeatureSettings = "tnum"), color = MaterialTheme.colorScheme.onSurface)
            }
        },
        confirmButton = { TextButton(onClick = { confirming = true }) { Text("I wrote it down") } },
        dismissButton = { TextButton(onClick = close) { Text("Later") } },
    )
}

/**
 * Adding a device, on a phone that already has the notes: hold the new one against it (NFC reads
 * its request while this phone is open) or scan the code it shows; either opens the approval
 * sheet. For a device with no camera to show its code, this phone's link code is the other way.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun AddDeviceSheet(workspace: Workspace, close: () -> Unit) {
    val context = LocalContext.current
    val clipboard = LocalClipboardManager.current
    var showing by remember { mutableStateOf(false) }
    val link = workspace.keys.value?.link
    ModalBottomSheet(onDismissRequest = close, sheetState = rememberBottomSheetState(SheetValue.Hidden, setOf(SheetValue.Hidden, SheetValue.Expanded))) {
        Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = 24.dp).padding(bottom = 32.dp)) {
            Text("Add a device", style = MaterialTheme.typography.headlineSmall, color = MaterialTheme.colorScheme.onSurface)
            Spacer(Modifier.height(8.dp))
            Text(
                "On the new device, sign in as ${workspace.name}. Then hold the two phones back to back, or scan the code it shows.",
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Spacer(Modifier.height(24.dp))
            Primary("Scan its code", {
                scan(context, { text ->
                    if (Sigil.device(text) != null) {
                        close()
                        workspace.approving = text
                    } else {
                        workspace.notice = Notice("That isn’t a new device’s code. Scan the one its Add this phone screen shows.")
                    }
                }) { workspace.notice = Notice(it) }
            }, Modifier.fillMaxWidth())
            if (link != null) {
                Spacer(Modifier.height(8.dp))
                if (!showing) {
                    TextButton(onClick = { showing = true }, modifier = Modifier.align(Alignment.CenterHorizontally)) { Text("Show a code for it to scan instead") }
                } else {
                    Spacer(Modifier.height(16.dp))
                    Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) { Qr(link, size = 220.dp) }
                    Spacer(Modifier.height(12.dp))
                    Text(
                        codeGroups(link),
                        style = MaterialTheme.typography.titleMedium.copy(fontFeatureSettings = "tnum"),
                        color = MaterialTheme.colorScheme.onSurface,
                        textAlign = TextAlign.Center,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    Text(
                        "The new device scans this, or types it under Use a recovery code.",
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        textAlign = TextAlign.Center,
                        modifier = Modifier.fillMaxWidth().padding(top = 4.dp),
                    )
                    TextButton(onClick = {
                        clipboard.setText(AnnotatedString(codeGroups(link)))
                        workspace.notice = Notice("Code copied")
                    }, modifier = Modifier.align(Alignment.CenterHorizontally)) { Text("Copy code") }
                }
            }
        }
    }
}

/**
 * The approval sheet (`docs/spec/sync/keys.yaml`, Approved): the new device's mark, read from the
 * request its camera or NFC field carried, to compare with the one on its screen; what adding it
 * gives it; and Add behind the system's own prompt, the one step a person takes.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ApproveSheet(workspace: Workspace, request: String, close: () -> Unit) {
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    val add = {
        close()
        scope.launch { if (workspace.unlock(request)) workspace.notice = Notice("Added") }
        Unit
    }
    val launcher = rememberAuthenticationLauncher { result -> if (result is AuthenticationResult.Success) add() }
    val manager = remember { BiometricManager.from(context) }
    val biometric = remember { manager.canAuthenticate(BiometricManager.Authenticators.BIOMETRIC_STRONG) == BiometricManager.BIOMETRIC_SUCCESS }
    val credential = remember {
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.R && manager.canAuthenticate(BiometricManager.Authenticators.DEVICE_CREDENTIAL) == BiometricManager.BIOMETRIC_SUCCESS
    }
    val spaces = workspace.spaces.results
    val names = spaces.map { workspace.name(it).ifEmpty { if (it.space.private) "a private space" else "an untitled space" } }
    ModalBottomSheet(onDismissRequest = close, sheetState = rememberBottomSheetState(SheetValue.Hidden, setOf(SheetValue.Hidden, SheetValue.Expanded))) {
        Column(Modifier.fillMaxWidth().padding(bottom = 24.dp)) {
            Column(Modifier.padding(horizontal = 24.dp)) {
                DeviceMark(request, 56.dp)
                Spacer(Modifier.height(16.dp))
                Text("Add the new phone?", style = MaterialTheme.typography.headlineSmall, color = MaterialTheme.colorScheme.onSurface)
                Spacer(Modifier.height(6.dp))
                Text("Check that this mark matches the one on its screen.", style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            Spacer(Modifier.height(12.dp))
            val sheet = ListItemDefaults.colors(containerColor = MaterialTheme.colorScheme.surfaceContainerLow)
            if (spaces.isNotEmpty()) {
                ListItem(
                    content = { Text(if (spaces.size == 1) "Reads your space" else "Reads all ${spaces.size} spaces") },
                    supportingContent = { Text(listed(names)) },
                    colors = sheet,
                    modifier = Modifier.padding(start = 8.dp),
                )
            }
            ListItem(
                content = { Text("Opens sealed pages") },
                supportingContent = { Text("The key stays on your devices") },
                colors = sheet,
                modifier = Modifier.padding(start = 8.dp),
            )
            Spacer(Modifier.height(12.dp))
            Column(Modifier.padding(horizontal = 24.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Primary(
                    when {
                        biometric -> "Add with fingerprint"
                        credential -> "Add with screen lock"
                        else -> "Add"
                    },
                    {
                        when {
                            biometric -> launcher.launch(biometricRequest("Add the new phone", AuthenticationRequest.Biometric.Fallback.DeviceCredential) {})
                            credential && Build.VERSION.SDK_INT >= Build.VERSION_CODES.R -> launcher.launch(credentialRequest("Add the new phone") {})
                            else -> add()
                        }
                    },
                    Modifier.fillMaxWidth(),
                    icon = if (biometric) R.drawable.ic_fingerprint else null,
                )
                Secondary("Not now", close, Modifier.fillMaxWidth())
            }
        }
    }
}

/** Names as a sentence lists them: "Personal, Work and Journal". */
fun listed(names: List<String>): String =
    if (names.size <= 1) names.joinToString() else names.dropLast(1).joinToString(", ") + " and " + names.last()

/**
 * A space's members, as Material's full-screen dialog for a task with a list: invite by name with
 * a role, each member under their mark with their role, which an owner changes or removes. In a
 * sealed space each member's code is checked in person before their devices get the key.
 */
@Composable
fun ShareDialog(workspace: Workspace, space: String, close: () -> Unit) {
    val scope = rememberCoroutineScope()
    val entry = workspace.entry(space)
    val members = remember(space) { workspace.client.pages<MemberRow>(workspace.scope, "members:list", mapOf("space" to space), 64.0) { it.id }.whole() }
    DisposableEffect(members) { onDispose { members.close() } }
    var name by remember { mutableStateOf("") }
    var role by remember { mutableStateOf("editor") }
    var verifying by remember { mutableStateOf(false) }
    val owner = entry?.member?.role == "owner"
    val private = entry?.space?.private == true
    val unverified = workspace.keys.value?.unverified?.toSet() ?: emptySet()
    val invite = {
        val invited = name.trim()
        if (invited.isNotEmpty()) {
            name = ""
            scope.launch { workspace.run("members:create", mapOf("space" to space, "name" to invited, "role" to role)) }
        }
    }
    Dialog(onDismissRequest = close, properties = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false)) {
        Surface(color = MaterialTheme.colorScheme.surface, modifier = Modifier.fillMaxSize()) {
            if (verifying) {
                Verify(workspace) { verifying = false }
                return@Surface
            }
            Column(Modifier.fillMaxSize().imePadding()) {
                Bar(navigation = { Close(close) }, title = entry?.let(workspace::name)?.ifEmpty { null } ?: "Members") {
                    if (owner) TextButton(onClick = { invite() }, enabled = name.isNotBlank()) { Text("Invite") }
                }
                LazyColumn(Modifier.weight(1f)) {
                    if (owner) {
                        item(key = "invite") {
                            TextField(
                                value = name,
                                onValueChange = { name = it },
                                placeholder = { Text("Invite by name") },
                                singleLine = true,
                                trailingIcon = { RoleMenu(role, enabled = true) { role = it } },
                                keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Words, imeAction = ImeAction.Send),
                                keyboardActions = KeyboardActions(onSend = { invite() }),
                                modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
                            )
                        }
                    }
                    item(key = "members") { Subheader("Members") }
                    if (members.status == Pages.Status.LoadingFirstPage) item(key = "loading") { Box(Modifier.fillMaxWidth().height(96.dp)) { Waiting() } }
                    items(members.results, key = { it.id }) { member ->
                        val you = member.user == workspace.user
                        ListItem(
                            content = { Text(if (you) "You" else member.name, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                            supportingContent = { Text(title(member.role) + if (private && !you && member.user in unverified) ". Code not checked yet" else "") },
                            leadingContent = { PersonMark(member.user, member.name, 40.dp) },
                            trailingContent = if (owner && !you) {
                                {
                                    RoleMenu(member.role, enabled = true, remove = { scope.launch { workspace.run("members:remove", mapOf("id" to member.id)) } }) { next ->
                                        scope.launch { workspace.run("members:update", mapOf("id" to member.id, "role" to next)) }
                                    }
                                }
                            } else {
                                null
                            },
                            colors = items(),
                        )
                    }
                    item(key = "foot") {
                        Text(
                            "Editors write pages. Viewers read them. Sealed pages open only on members’ own devices.",
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.padding(horizontal = 16.dp, vertical = 16.dp),
                        )
                        if (private) {
                            TextButton(onClick = { verifying = true }, modifier = Modifier.padding(horizontal = 4.dp)) { Text("Check codes in person") }
                        }
                    }
                }
            }
        }
    }
}

private fun title(role: String): String = role.replaceFirstChar { it.uppercase() }

/** A role as Material's outlined menu button, its menu each role with what it can do, and Remove. */
@Composable
private fun RoleMenu(role: String, enabled: Boolean, remove: (() -> Unit)? = null, change: (String) -> Unit) {
    var open by remember { mutableStateOf(false) }
    Box(Modifier.padding(end = 4.dp)) {
        OutlinedButton(onClick = { open = true }, enabled = enabled, contentPadding = PaddingValues(start = 12.dp, end = 8.dp), modifier = Modifier.height(32.dp)) {
            Text(title(role), style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.onSurface)
            Glyph(Icon.expand, size = 18.dp, tint = MaterialTheme.colorScheme.onSurface)
        }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            for ((value, line) in ROLES) {
                DropdownMenuItem(
                    text = {
                        Column {
                            Text(title(value))
                            Text(line, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                    },
                    trailingIcon = { if (value == role) Glyph(Icon.check, size = 20.dp) },
                    onClick = {
                        open = false
                        if (value != role) change(value)
                    },
                )
            }
            remove?.let {
                HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
                DropdownMenuItem(text = { Text("Remove from space") }, onClick = {
                    open = false
                    it()
                })
            }
        }
    }
}

/**
 * Checking codes in person: this account's fingerprint as a code with its 40 digits under it, and
 * the other person's read by the camera, which `keys.unlock` pins (`docs/spec/sync/keys.yaml`, Texts).
 */
@Composable
private fun Verify(workspace: Workspace, done: () -> Unit) {
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    var scanning by remember { mutableStateOf(false) }
    val fingerprint = workspace.keys.value?.fingerprint
    Column(Modifier.fillMaxSize()) {
        Bar(navigation = { Close(done) }, title = "Check codes")
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(horizontal = 24.dp), horizontalAlignment = Alignment.CenterHorizontally) {
            SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
                SegmentedButton(selected = !scanning, onClick = { scanning = false }, shape = SegmentedButtonDefaults.itemShape(0, 2)) { Text("My code") }
                SegmentedButton(selected = scanning, onClick = { scanning = true }, shape = SegmentedButtonDefaults.itemShape(1, 2)) { Text("Scan theirs") }
            }
            Spacer(Modifier.height(32.dp))
            if (!scanning) {
                if (fingerprint == null) {
                    SealedRow(locked = workspace.locked)
                } else {
                    Qr(fingerprint)
                    Spacer(Modifier.height(16.dp))
                    Text(
                        grouped(fingerprint, 5, " ").chunked(24).joinToString("\n") { it.trim() },
                        style = MaterialTheme.typography.titleMedium.copy(fontFeatureSettings = "tnum"),
                        color = MaterialTheme.colorScheme.onSurface,
                        textAlign = TextAlign.Center,
                    )
                    Spacer(Modifier.height(16.dp))
                    Text("Ask them to scan this, then scan theirs.", style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            } else {
                Text(
                    "Scan the code on their phone. Once it matches, their devices get this space’s key.",
                    style = MaterialTheme.typography.bodyLarge,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Spacer(Modifier.height(24.dp))
                Primary("Scan their code", {
                    scan(context, { text -> scope.launch { if (workspace.unlock(text)) done() } }) { workspace.notice = Notice(it) }
                }, Modifier.fillMaxWidth())
            }
        }
    }
}

private val ROLES = listOf(
    "owner" to "Edits pages and manages members",
    "editor" to "Edits pages",
    "viewer" to "Reads pages",
)
