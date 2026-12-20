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
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.input.clearText
import androidx.compose.foundation.text.input.rememberTextFieldState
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
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SearchBarDefaults
import androidx.compose.material3.SearchBarValue
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SheetValue
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.rememberBottomSheetState
import androidx.compose.material3.rememberSearchBarState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.convex.android.EmbeddedErrorCode
import kotlinx.coroutines.launch

@Composable
private fun cardItemColors() = ListItemDefaults.colors(containerColor = MaterialTheme.colorScheme.surfaceContainerLow)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SearchScreen(workspace: Workspace, search: SearchModel) {
    val field = rememberTextFieldState(search.query.value)
    val bar = rememberSearchBarState(initialValue = SearchBarValue.Expanded)
    val phase by search.phase.collectAsStateWithLifecycle()
    LaunchedEffect(field) {
        snapshotFlow { field.text.toString() }.collect(search::type)
    }

    Column(
        Modifier
            .fillMaxSize()
            .windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Top + WindowInsetsSides.Horizontal)),
    ) {
        SearchBarDefaults.InputField(
            textFieldState = field,
            searchBarState = bar,
            onSearch = {},
            modifier = Modifier.fillMaxWidth(),
            placeholder = { Text("Search") },
            leadingIcon = { IconButton(onClick = workspace::back) { Glyph(Icon.back, description = "Back") } },
            trailingIcon = {
                if (field.text.isNotEmpty()) {
                    IconButton(onClick = { field.clearText() }) {
                        Glyph(Icon.close, description = "Clear")
                    }
                }
            },
        )
        HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
        Box(Modifier.fillMaxSize()) {
            when (val current = phase) {
                SearchModel.Phase.Blank -> Empty("Search every space", "Find notes by title or text.")
                SearchModel.Phase.Asked -> Waiting()
                is SearchModel.Phase.Done -> if (current.pages.isEmpty() && current.texts.isEmpty() && !current.more) {
                    Empty("No matches for “${current.query}”", "Check spelling or try fewer words.")
                } else {
                    LazyColumn(
                        Modifier.fillMaxSize(),
                        contentPadding = PaddingValues(bottom = 32.dp),
                    ) {
                        if (current.pages.isNotEmpty()) {
                            item(key = "pages-header") { SectionLabel("Notes") }
                            item(key = "pages-card") {
                                SectionCard {
                                    current.pages.forEachIndexed { index, found ->
                                        if (index > 0) SearchHairline()
                                        val spaceName = workspace.entry(found.space)?.let(workspace::name)
                                        ListItem(
                                            content = {
                                                Text(
                                                    found.page.name.ifEmpty { "Untitled" },
                                                    maxLines = 1,
                                                    overflow = TextOverflow.Ellipsis,
                                                )
                                            },
                                            supportingContent = spaceName?.takeIf { it.isNotEmpty() }?.let {
                                                { Text(it) }
                                            },
                                            leadingContent = {
                                                PageIcon(found.page.icon, size = 22.dp, fallbackGlyph = true)
                                            },
                                            colors = cardItemColors(),
                                            modifier = Modifier.clickable {
                                                workspace.go(Route.Page(found.page.id, found.space))
                                            },
                                        )
                                    }
                                }
                            }
                        }
                        if (current.texts.isNotEmpty()) {
                            item(key = "texts-header") { SectionLabel("In notes") }
                            item(key = "texts-card") {
                                SectionCard {
                                    current.texts.forEachIndexed { index, found ->
                                        if (index > 0) SearchHairline()
                                        val snippet = found.snippet
                                        val line = buildAnnotatedString {
                                            append(snippet.text.substring(0, snippet.from))
                                            withStyle(
                                                SpanStyle(
                                                    fontWeight = FontWeight.SemiBold,
                                                    color = MaterialTheme.colorScheme.onSurface,
                                                ),
                                            ) {
                                                append(snippet.text.substring(snippet.from, snippet.to))
                                            }
                                            append(snippet.text.substring(snippet.to))
                                        }
                                        ListItem(
                                            content = {
                                                Text(
                                                    found.title.ifEmpty { "Untitled" },
                                                    maxLines = 1,
                                                    overflow = TextOverflow.Ellipsis,
                                                )
                                            },
                                            supportingContent = {
                                                Text(line, maxLines = 2, overflow = TextOverflow.Ellipsis)
                                            },
                                            colors = cardItemColors(),
                                            modifier = Modifier.clickable {
                                                workspace.go(Route.Page(found.hit.page, found.space))
                                            },
                                        )
                                    }
                                }
                            }
                        }
                        if (current.more) {
                            item(key = "more") {
                                Further(current.pages.size + current.texts.size, search::loadMore)
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun SearchHairline() {
    HorizontalDivider(
        Modifier.padding(horizontal = 16.dp),
        thickness = 0.5.dp,
        color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f),
    )
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun TrashScreen(workspace: Workspace, trash: TrashModel) {
    val scope = rememberCoroutineScope()
    val scrollBehavior = TopAppBarDefaults.pinnedScrollBehavior()
    val phase by trash.phase.collectAsStateWithLifecycle()
    val purging by trash.confirmPurge.collectAsStateWithLifecycle()

    Scaffold(
        modifier = Modifier.nestedScroll(scrollBehavior.nestedScrollConnection),
        containerColor = MaterialTheme.colorScheme.surface,
        contentWindowInsets = WindowInsets(0),
        topBar = {
            AppTopBar(
                navigation = { Back(workspace) },
                title = "Trash",
                scrollBehavior = scrollBehavior,
            )
        },
    ) { padding ->
        LazyColumn(
            Modifier.fillMaxSize(),
            contentPadding = PaddingValues(top = padding.calculateTopPadding() + 4.dp, bottom = 48.dp),
        ) {
            when (val current = phase) {
                TrashModel.Phase.Asked -> item(key = "loading") {
                    Box(Modifier.fillMaxWidth().height(96.dp)) { Waiting() }
                }
                is TrashModel.Phase.Ready -> if (current.items.isEmpty() && !current.more) {
                    item(key = "empty") {
                        Empty("Trash is empty", "Deleted notes stay here for 30 days.")
                    }
                } else {
                    item(key = "trash-card") {
                        SectionCard {
                            current.items.forEachIndexed { index, item ->
                                if (index > 0) SearchHairline()
                                var menu by remember { mutableStateOf(false) }
                                val from = workspace.name(item.entry).ifEmpty { "Untitled space" }
                                val whenTrashed = item.page.trashedAt
                                    ?.let(::relative)
                                    ?.replaceFirstChar { it.lowercase() }
                                    .orEmpty()
                                ListItem(
                                    content = {
                                        Text(
                                            item.page.name.ifEmpty { "Untitled" },
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                    },
                                    supportingContent = {
                                        Text(
                                            "$from · $whenTrashed",
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                    },
                                    trailingContent = {
                                        Row(verticalAlignment = Alignment.CenterVertically) {
                                            TextButton(onClick = { scope.launch { workspace.restore(item.page.id) } }) {
                                                Text("Restore")
                                            }
                                            Box {
                                                IconButton(onClick = { menu = true }) {
                                                    Glyph(Icon.more, description = "More")
                                                }
                                                DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                                                    DropdownMenuItem(
                                                        text = { Text("Delete forever", color = MaterialTheme.colorScheme.error) },
                                                        leadingIcon = {
                                                            Glyph(Icon.trash, size = 20.dp, tint = MaterialTheme.colorScheme.error)
                                                        },
                                                        onClick = {
                                                            menu = false
                                                            trash.askPurge(item.page)
                                                        },
                                                    )
                                                }
                                            }
                                        }
                                    },
                                    colors = cardItemColors(),
                                )
                            }
                        }
                    }
                }
            }
            val ready = phase as? TrashModel.Phase.Ready
            if (ready != null && ready.more) {
                item(key = "more") { Further(ready.items.size, trash::loadMore) }
            }
        }
    }

    purging?.let { page ->
        AlertDialog(
            onDismissRequest = trash::cancelPurge,
            title = { Text("Delete forever?") },
            text = {
                Text("${page.name.ifEmpty { "Untitled" }} and its subpages will be deleted on every device. This can’t be undone.")
            },
            confirmButton = {
                TextButton(
                    onClick = {
                        trash.cancelPurge()
                        scope.launch { workspace.purge(page.id) }
                    },
                ) {
                    Text("Delete forever", color = MaterialTheme.colorScheme.error)
                }
            },
            dismissButton = { TextButton(onClick = trash::cancelPurge) { Text("Cancel") } },
        )
    }
}

private sealed interface DevicesDialog {
    data object None : DevicesDialog

    data class ShowRecovery(val code: String) : DevicesDialog

    data class ConfirmRecovery(val code: String) : DevicesDialog

    data class ConfirmRemove(val device: DeviceRow) : DevicesDialog
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun DevicesScreen(workspace: Workspace) {
    val scope = rememberCoroutineScope()
    val scrollBehavior = TopAppBarDefaults.pinnedScrollBehavior()
    var dialog by remember { mutableStateOf<DevicesDialog>(DevicesDialog.None) }

    val sync by workspace.sync.collectAsStateWithLifecycle()
    val keysState by workspace.keys.state.collectAsStateWithLifecycle()
    val devicesState by workspace.devices.state.collectAsStateWithLifecycle()
    val keys = keysState.valueOrNull

    Scaffold(
        modifier = Modifier.nestedScroll(scrollBehavior.nestedScrollConnection),
        containerColor = MaterialTheme.colorScheme.surface,
        contentWindowInsets = WindowInsets(0),
        topBar = {
            AppTopBar(
                navigation = { Back(workspace) },
                title = "Devices",
                scrollBehavior = scrollBehavior,
            )
        },
    ) { padding ->
        LazyColumn(
            Modifier.fillMaxSize(),
            contentPadding = PaddingValues(top = padding.calculateTopPadding() + 4.dp, bottom = 48.dp),
        ) {
            when (val current = devicesState) {
                QueryState.Asked -> item(key = "loading") {
                    Box(Modifier.fillMaxWidth().height(96.dp)) { Waiting() }
                }
                is QueryState.Failed -> item(key = "failed") {
                    Empty(
                        "Devices didn’t load",
                        if (current.code == EmbeddedErrorCode.UNHELD) {
                            Failure.Said("Available once this phone is back online.")
                        } else {
                            current.failure
                        },
                    )
                }
                is QueryState.Ready -> {
                    val sorted = current.value.sortedWith(compareBy<DeviceRow>({ !it.current }, { it.name.lowercase() }))
                    item(key = "devices-card") {
                        SectionCard {
                            sorted.forEachIndexed { index, device ->
                                if (index > 0) SearchHairline()
                                var menu by remember { mutableStateOf(false) }
                                ListItem(
                                    content = {
                                        Text(if (device.current) "This phone" else device.name.ifEmpty { "Unnamed device" })
                                    },
                                    supportingContent = if (device.current) {
                                        {
                                            Text(
                                                if (sync.unsent > 0) {
                                                    "${counted(sync.unsent, "edit")} waiting to send"
                                                } else {
                                                    "Up to date"
                                                },
                                            )
                                        }
                                    } else {
                                        null
                                    },
                                    leadingContent = { DeviceMark(device.device.raw, 32.dp) },
                                    trailingContent = if (device.current) {
                                        null
                                    } else {
                                        {
                                            Box {
                                                IconButton(onClick = { menu = true }) {
                                                    Glyph(Icon.more, description = "More")
                                                }
                                                DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                                                    DropdownMenuItem(
                                                        text = { Text("Remove", color = MaterialTheme.colorScheme.error) },
                                                        onClick = {
                                                            menu = false
                                                            dialog = DevicesDialog.ConfirmRemove(device)
                                                        },
                                                    )
                                                }
                                            }
                                        }
                                    },
                                    colors = cardItemColors(),
                                )
                            }
                        }
                    }
                }
            }
            item(key = "actions-header") { SectionLabel("Access") }
            item(key = "actions-card") {
                SectionCard {
                    if (keys?.locked == true) {
                        ListItem(
                            content = { Text("Add this phone") },
                            trailingContent = { Glyph(Icon.disclosure, size = 20.dp, tint = MaterialTheme.colorScheme.onSurfaceVariant) },
                            colors = cardItemColors(),
                            modifier = Modifier.clickable { workspace.go(Route.Locked) },
                        )
                    } else {
                        ListItem(
                            content = { Text("Add a device") },
                            trailingContent = { Glyph(Icon.disclosure, size = 20.dp, tint = MaterialTheme.colorScheme.onSurfaceVariant) },
                            colors = cardItemColors(),
                            modifier = Modifier.clickable(enabled = keys != null) {
                                workspace.openOverlay(WorkspaceOverlay.AddDevice)
                            },
                        )
                    }
                    SearchHairline()
                    val recovery = keys?.recovery
                    ListItem(
                        content = { Text("Recovery code") },
                        supportingContent = keys?.let {
                            { Text(if (recovery != null) "Save a backup code to add devices later" else "Saved and verified") }
                        },
                        colors = cardItemColors(),
                        modifier = Modifier.clickable(enabled = recovery != null) {
                            if (recovery != null) dialog = DevicesDialog.ShowRecovery(recovery)
                        },
                    )
                }
            }
        }
    }

    when (val current = dialog) {
        DevicesDialog.None -> Unit
        is DevicesDialog.ShowRecovery -> AlertDialog(
            onDismissRequest = { dialog = DevicesDialog.None },
            title = { Text("Recovery code") },
            text = {
                Column {
                    Text(
                        "Keep this somewhere safe. If you lose your devices, it unlocks a new one.",
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    Spacer(Modifier.height(16.dp))
                    Text(
                        codeGroups(current.code),
                        style = MaterialTheme.typography.titleLarge.copy(fontFeatureSettings = "tnum"),
                        color = MaterialTheme.colorScheme.onSurface,
                    )
                }
            },
            confirmButton = {
                TextButton(onClick = { dialog = DevicesDialog.ConfirmRecovery(current.code) }) {
                    Text("I saved it")
                }
            },
            dismissButton = { TextButton(onClick = { dialog = DevicesDialog.None }) { Text("Later") } },
        )
        is DevicesDialog.ConfirmRecovery -> CodeDialog(
            title = "Confirm recovery code",
            hint = "Enter the code you wrote down to verify it.",
            action = "Verify",
            close = { dialog = DevicesDialog.ShowRecovery(current.code) },
        ) { text ->
            scope.launch {
                if (workspace.unlock(text)) dialog = DevicesDialog.None
            }
        }
        is DevicesDialog.ConfirmRemove -> AlertDialog(
            onDismissRequest = { dialog = DevicesDialog.None },
            title = { Text("Remove ${current.device.name.ifEmpty { "this device" }}?") },
            text = { Text("It will no longer open your sealed spaces.") },
            confirmButton = {
                TextButton(
                    onClick = {
                        val key = current.device.device
                        dialog = DevicesDialog.None
                        scope.launch { workspace.removeDevice(key) }
                    },
                ) {
                    Text("Remove", color = MaterialTheme.colorScheme.error)
                }
            },
            dismissButton = { TextButton(onClick = { dialog = DevicesDialog.None }) { Text("Cancel") } },
        )
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun AddDeviceSheet(workspace: Workspace, close: () -> Unit) {
    val context = LocalContext.current
    val clipboard = LocalClipboard.current
    val scope = rememberCoroutineScope()
    var showingLink by remember { mutableStateOf(false) }
    var feedback by remember { mutableStateOf<String?>(null) }
    val keysState by workspace.keys.state.collectAsStateWithLifecycle()
    val link = keysState.valueOrNull?.link

    ModalBottomSheet(
        onDismissRequest = close,
        sheetState = rememberBottomSheetState(SheetValue.Hidden, setOf(SheetValue.Hidden, SheetValue.Expanded)),
    ) {
        Column(
            Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 24.dp)
                .padding(bottom = 32.dp),
        ) {
            Text("Add a device", style = MaterialTheme.typography.headlineSmall, color = MaterialTheme.colorScheme.onSurface)
            Spacer(Modifier.height(8.dp))
            Text(
                "Sign in as ${workspace.name} on the new device, then hold the phones together or scan its code.",
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Spacer(Modifier.height(24.dp))
            Primary(
                "Scan its code",
                {
                    feedback = null
                    scan(
                        context,
                        { text ->
                            if (Sigil.device(text) != null) {
                                workspace.requestApproval(text)
                            } else {
                                feedback = "That isn’t a new device’s code."
                            }
                        },
                    ) { feedback = it?.message }
                },
                Modifier.fillMaxWidth(),
            )
            feedback?.let {
                Spacer(Modifier.height(12.dp))
                Text(it, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            if (link != null) {
                Spacer(Modifier.height(8.dp))
                if (!showingLink) {
                    TextButton(
                        onClick = { showingLink = true },
                        modifier = Modifier.align(Alignment.CenterHorizontally),
                    ) {
                        Text("Show a code instead")
                    }
                } else {
                    Spacer(Modifier.height(16.dp))
                    Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
                        Qr(link, size = 220.dp)
                    }
                    Spacer(Modifier.height(12.dp))
                    Text(
                        codeGroups(link),
                        style = MaterialTheme.typography.titleMedium.copy(fontFeatureSettings = "tnum"),
                        color = MaterialTheme.colorScheme.onSurface,
                        textAlign = TextAlign.Center,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    TextButton(
                        onClick = {
                            scope.launch { clipboard.setClipEntry(plainClip(codeGroups(link))) }
                            feedback = "Code copied"
                        },
                        modifier = Modifier.align(Alignment.CenterHorizontally),
                    ) {
                        Text("Copy code")
                    }
                }
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ApproveSheet(workspace: Workspace, request: String, close: () -> Unit) {
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    val add = {
        close()
        scope.launch {
            if (workspace.unlock(request)) workspace.showNotice(Notice("Device added"))
        }
        Unit
    }
    val launcher = rememberAuthenticationLauncher { result ->
        if (result is AuthenticationResult.Success) add()
    }
    val manager = remember { BiometricManager.from(context) }
    val biometric = remember {
        manager.canAuthenticate(BiometricManager.Authenticators.BIOMETRIC_STRONG) == BiometricManager.BIOMETRIC_SUCCESS
    }
    val credential = remember {
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.R &&
            manager.canAuthenticate(BiometricManager.Authenticators.DEVICE_CREDENTIAL) == BiometricManager.BIOMETRIC_SUCCESS
    }
    val spacesState by workspace.spaces.state.collectAsStateWithLifecycle()
    val spaces = spacesState.items
    val more = !spacesState.isExhausted
    val names = spaces.map {
        workspace.name(it).ifEmpty { if (it.space.isPrivate) "a sealed space" else "an untitled space" }
    }

    ModalBottomSheet(
        onDismissRequest = close,
        sheetState = rememberBottomSheetState(SheetValue.Hidden, setOf(SheetValue.Hidden, SheetValue.Expanded)),
    ) {
        Column(Modifier.fillMaxWidth().padding(bottom = 24.dp)) {
            Column(Modifier.padding(horizontal = 24.dp)) {
                DeviceMark(request, 56.dp)
                Spacer(Modifier.height(16.dp))
                Text("Add this device?", style = MaterialTheme.typography.headlineSmall, color = MaterialTheme.colorScheme.onSurface)
                Spacer(Modifier.height(6.dp))
                Text(
                    "Confirm this mark matches the one on its screen.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            Spacer(Modifier.height(12.dp))
            val sheetColors = ListItemDefaults.colors(containerColor = MaterialTheme.colorScheme.surfaceContainerLow)
            if (spaces.isNotEmpty()) {
                ListItem(
                    content = {
                        Text(
                            when {
                                more -> "Reads all your spaces"
                                spaces.size == 1 -> "Reads your space"
                                else -> "Reads all ${spaces.size} spaces"
                            },
                        )
                    },
                    supportingContent = { Text(listed(names) + if (more) " and more" else "") },
                    colors = sheetColors,
                    modifier = Modifier.padding(horizontal = 8.dp),
                )
            }
            ListItem(
                content = { Text("Opens sealed notes") },
                supportingContent = { Text("Keys stay on your devices") },
                colors = sheetColors,
                modifier = Modifier.padding(horizontal = 8.dp),
            )
            Spacer(Modifier.height(16.dp))
            Column(Modifier.padding(horizontal = 24.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Primary(
                    label = when {
                        biometric -> "Add with fingerprint"
                        credential -> "Add with screen lock"
                        else -> "Add"
                    },
                    run = {
                        when {
                            biometric -> launcher.launch(
                                biometricRequest("Add device", AuthenticationRequest.Biometric.Fallback.DeviceCredential) {},
                            )
                            credential && Build.VERSION.SDK_INT >= Build.VERSION_CODES.R -> launcher.launch(
                                credentialRequest("Add device") {},
                            )
                            else -> add()
                        }
                    },
                    modifier = Modifier.fillMaxWidth(),
                    icon = if (biometric) R.drawable.ic_fingerprint else null,
                )
                Secondary("Cancel", close, Modifier.fillMaxWidth())
            }
        }
    }
}

fun listed(names: List<String>): String =
    if (names.size <= 1) names.joinToString() else names.dropLast(1).joinToString(", ") + " and " + names.last()

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun Verify(workspace: Workspace, done: () -> Unit) {
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    var mode by remember { mutableStateOf<VerifyTab>(VerifyTab.Mine) }
    val check = when (val now = mode) {
        VerifyTab.Mine -> Check.Idle
        is VerifyTab.Camera -> now.check
        is VerifyTab.Keyboard -> now.check
    }
    val verify: (String) -> Unit = { text ->
        mode = mode.with(Check.Busy)
        scope.launch {
            when (val refused = workspace.unlocked(text)) {
                null -> done()
                else -> mode = mode.with(Check.Told(refused.told))
            }
        }
    }
    val told = when (val now = check) {
        is Check.Told -> now.message
        Check.Idle, Check.Busy -> null
    }
    val keysState by workspace.keys.state.collectAsStateWithLifecycle()
    val fingerprint = keysState.valueOrNull?.fingerprint
    val locked = keysState.valueOrNull?.locked == true

    Column(Modifier.fillMaxSize()) {
        AppTopBar(navigation = { Close(done) }, title = "Check codes")
        Column(
            Modifier
                .weight(1f)
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 24.dp, vertical = 12.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
                SegmentedButton(
                    selected = mode == VerifyTab.Mine,
                    onClick = { mode = VerifyTab.Mine },
                    shape = SegmentedButtonDefaults.itemShape(0, 2),
                ) {
                    Text("My code")
                }
                SegmentedButton(
                    selected = mode != VerifyTab.Mine,
                    onClick = { if (mode == VerifyTab.Mine) mode = VerifyTab.Camera(Check.Idle) },
                    shape = SegmentedButtonDefaults.itemShape(1, 2),
                ) {
                    Text("Scan theirs")
                }
            }
            Spacer(Modifier.height(32.dp))
            if (mode == VerifyTab.Mine) {
                if (fingerprint == null) {
                    SealedRow(kind = if (locked) SealedKind.LockedDevice else SealedKind.WaitingForKey)
                } else {
                    Qr(fingerprint)
                    Spacer(Modifier.height(16.dp))
                    Text(
                        grouped(fingerprint, 5, " ").chunked(24).joinToString("\n") { it.trim() },
                        style = MaterialTheme.typography.titleMedium.copy(fontFeatureSettings = "tnum"),
                        color = MaterialTheme.colorScheme.onSurface,
                        textAlign = TextAlign.Center,
                    )
                }
            } else {
                Text(
                    "Scan the code on their phone to verify their key.",
                    style = MaterialTheme.typography.bodyLarge,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Spacer(Modifier.height(24.dp))
                Primary(
                    "Scan their code",
                    { scan(context, verify) { mode = mode.with(it?.let { told -> Check.Told(told.message) } ?: Check.Idle) } },
                    Modifier.fillMaxWidth(),
                )
                TextButton(onClick = { mode = VerifyTab.Keyboard(Check.Idle) }) {
                    Text("Type the code instead", style = MaterialTheme.typography.labelLarge)
                }
                if (told != null && mode is VerifyTab.Camera) {
                    Spacer(Modifier.height(12.dp))
                    Text(
                        told,
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        textAlign = TextAlign.Center,
                    )
                }
            }
        }
    }

    if (mode is VerifyTab.Keyboard) {
        CodeDialog(
            title = "Type their code",
            hint = "Type the 40 digits under the code on their phone. It shows you're sharing with them, not someone posing as them.",
            action = "Verify",
            close = { mode = VerifyTab.Camera(Check.Idle) },
            placeholder = "40 digits",
            keyboard = KeyboardType.Number,
            refusal = told,
            busy = check == Check.Busy,
            edited = { if (told != null) mode = mode.with(Check.Idle) },
            submit = verify,
        )
    }
}

/**
 * The verify card's one state: showing this account's code, or checking theirs by scanning or by
 * typing it, each holding where its check stands.
 */
private sealed interface VerifyTab {
    data object Mine : VerifyTab

    data class Camera(val check: Check) : VerifyTab

    data class Keyboard(val check: Check) : VerifyTab

    /** The same way of checking, its check moved to `check`. */
    fun with(check: Check): VerifyTab = when (this) {
        Mine -> Mine
        is Camera -> Camera(check)
        is Keyboard -> Keyboard(check)
    }
}

/** Where the verify card's check of a code stands: a refusal shows on the card until the code is edited or the dialog cancelled. */
private sealed interface Check {
    data object Idle : Check

    data object Busy : Check

    data class Told(val message: String) : Check
}
