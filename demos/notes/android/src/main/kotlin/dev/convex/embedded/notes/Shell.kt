package dev.convex.embedded.notes

import androidx.compose.runtime.derivedStateOf
import androidx.compose.material3.CenterAlignedTopAppBar
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.isImeVisible
import androidx.compose.foundation.layout.heightIn
import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DrawerValue
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalDrawerSheet
import androidx.compose.material3.ModalNavigationDrawer
import androidx.compose.material3.NavigationDrawerItem
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Snackbar
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.SnackbarResult
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TextField
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.VerticalDivider
import androidx.compose.material3.rememberDrawerState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.draw.clip
import androidx.compose.material3.ButtonDefaults
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch

/** The app: sign-in until a name is given, then the workspace. */
@Composable
fun NotesScreen(app: AppModel) {
    NotesTheme(dark = app.dark ?: isSystemInDarkTheme()) {
        Surface(color = MaterialTheme.colorScheme.surface, modifier = Modifier.fillMaxSize()) {
            when (val auth = app.auth) {
                is AppModel.Auth.SignedIn -> Shell(auth.workspace)
                AppModel.Auth.Restore -> Waiting()
                AppModel.Auth.SignedOut, is AppModel.Auth.Failed, is AppModel.Auth.Entry, is AppModel.Auth.Exit -> SignInScreen(app)
            }
        }
    }
}

/**
 * The workspace: a stack of screens over Home, and Material's navigation drawer beside them. Wide,
 * Home stays as a list pane and the screen on top of the stack opens beside it. A notice shows as
 * one snackbar; a request a camera or NFC read opens the approval sheet over whatever is showing.
 */
@Composable
fun Shell(workspace: Workspace) {
    val scope = rememberCoroutineScope()
    val snackbar = remember { SnackbarHostState() }
    val drawer = rememberDrawerState(DrawerValue.Closed)
    LaunchedEffect(workspace.notice) {
        val notice = workspace.notice ?: return@LaunchedEffect
        val result = snackbar.showSnackbar(notice.message, actionLabel = notice.action, duration = when { notice.lasting -> SnackbarDuration.Indefinite; notice.action != null -> SnackbarDuration.Long; else -> SnackbarDuration.Short })
        if (result == SnackbarResult.ActionPerformed) notice.run?.invoke()
        if (workspace.notice == notice) workspace.notice = null
    }
    BackHandler(enabled = workspace.stack.isNotEmpty()) { workspace.back() }
    val menu = {
        scope.launch { drawer.open() }
        Unit
    }
    BackHandler(enabled = drawer.isOpen) { scope.launch { drawer.close() } }
    ModalNavigationDrawer(drawerState = drawer, drawerContent = { Drawer(workspace) { scope.launch { drawer.close() } } }) {
        BoxWithConstraints(Modifier.fillMaxSize()) {
            if (maxWidth >= 840.dp) {
                Row(Modifier.fillMaxSize()) {
                    Box(Modifier.width(400.dp).fillMaxHeight()) { HomeScreen(workspace, menu) }
                    VerticalDivider(color = MaterialTheme.colorScheme.outlineVariant)
                    Box(Modifier.weight(1f).fillMaxHeight()) {
                        val route = workspace.route
                        if (route != Route.Home) Screen(workspace, route, menu)
                    }
                }
            } else {
                AnimatedContent(
                    workspace.route,
                    transitionSpec = { fadeIn(tween(Theme.motionStandard)) togetherWith fadeOut(tween(Theme.motionQuick)) },
                    label = "route",
                ) { route -> Screen(workspace, route, menu) }
            }
            // Clear of the pen on a space and the bottom app bar on a page; elsewhere nothing sits there.
            val clear = if (workspace.route is Route.Space || workspace.route is Route.Page) 88.dp else 16.dp
            SnackbarHost(snackbar, Modifier.align(Alignment.BottomCenter).windowInsetsPadding(WindowInsets.safeDrawing).imePadding().padding(bottom = clear)) { data ->
                Snackbar(data, actionColor = MaterialTheme.colorScheme.inverseOnSurface)
            }
        }
    }
    workspace.approving?.let { request -> ApproveSheet(workspace, request) { workspace.approving = null } }
}

@Composable
private fun Screen(workspace: Workspace, route: Route, menu: () -> Unit) {
    when (route) {
        Route.Home -> HomeScreen(workspace, menu)
        is Route.Space -> SpaceScreen(workspace, route.id)
        is Route.Page -> workspace.page(route.id, route.space)?.let { PageScreen(workspace, it) } ?: Waiting()
        is Route.History -> workspace.page(route.id, route.space)?.let { HistoryScreen(workspace, it) } ?: Waiting()
        Route.Search -> SearchScreen(workspace)
        Route.Trash -> TrashScreen(workspace)
        Route.Devices -> DevicesScreen(workspace)
        Route.Locked -> LockedScreen(workspace)
        is Route.Join -> JoinScreen(workspace, route.text)
    }
}

/** Material's navigation drawer: who is signed in and where their edits stand, then the app's places. */
@Composable
private fun Drawer(workspace: Workspace, close: () -> Unit) {
    val scope = rememberCoroutineScope()
    val app = workspace.app
    var why by remember { mutableStateOf(false) }
    val failure = app.connection.failure
    // The drawer is composed while closed: it recomposes when the line changes, never on a write's count alone.
    val line by remember(app) { derivedStateOf { standing(app.connection, app.session) } }
    ModalDrawerSheet(drawerContainerColor = MaterialTheme.colorScheme.surface) {
        Column(Modifier.padding(horizontal = 28.dp).padding(top = 28.dp, bottom = 16.dp)) {
            Text(workspace.name, style = MaterialTheme.typography.titleLarge, color = MaterialTheme.colorScheme.onSurface)
            Spacer(Modifier.height(4.dp))
            Text(
                line ?: "Up to date",
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            if (failure != null) {
                TextButton(onClick = { why = true }, modifier = Modifier.padding(top = 4.dp)) { Text("Why sync stopped") }
            }
        }
        val place = { route: Route ->
            close()
            workspace.go(route, replace = route == Route.Home)
        }
        NavigationDrawerItem(label = { Text("Home") }, selected = workspace.route == Route.Home, onClick = { place(Route.Home) }, modifier = Modifier.padding(horizontal = 12.dp))
        NavigationDrawerItem(label = { Text("Devices") }, selected = workspace.route == Route.Devices, onClick = { place(Route.Devices) }, modifier = Modifier.padding(horizontal = 12.dp))
        NavigationDrawerItem(label = { Text("Trash") }, selected = workspace.route == Route.Trash, onClick = { place(Route.Trash) }, modifier = Modifier.padding(horizontal = 12.dp))
        HorizontalDivider(Modifier.padding(horizontal = 28.dp, vertical = 8.dp), color = MaterialTheme.colorScheme.outlineVariant)
        NavigationDrawerItem(
            label = { Text("Sign out") },
            selected = false,
            onClick = {
                close()
                scope.launch { app.signOut() }
            },
            modifier = Modifier.padding(horizontal = 12.dp),
        )
    }
    if (why && failure != null) Stopped(failure, app.connection.unsent) { why = false }
}

/**
 * Sign-in with a username and a passkey (`convex/auth.ts`): a free username makes an account with a
 * new passkey, a taken one asks for its passkey.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun SignInScreen(app: AppModel) {
    val scope = rememberCoroutineScope()
    val activity = LocalContext.current
    var name by remember { mutableStateOf("") }
    val entered = app.auth is AppModel.Auth.Entry
    val submit = { if (name.isNotBlank() && !entered) scope.launch { app.signIn(name.trim(), activity) } }
    val failure = (app.auth as? AppModel.Auth.Failed)?.failure
    val form = @Composable {
        Column(Modifier.widthIn(max = 380.dp).fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(16.dp)) {
            OutlinedTextField(
                value = name,
                onValueChange = { name = it },
                label = { Text("Username") },
                singleLine = true,
                enabled = !entered,
                isError = failure != null,
                supportingText = failure?.let { { Column { Text(it.message); if (it is Failure.Unsaid) Details(it.code) } } },
                keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.None, autoCorrectEnabled = false, keyboardType = KeyboardType.Ascii, imeAction = ImeAction.Go),
                keyboardActions = KeyboardActions(onGo = { submit() }),
                modifier = Modifier.fillMaxWidth(),
            )
            Button(
                onClick = { submit() },
                enabled = name.isNotBlank() && !entered,
                colors = ButtonDefaults.buttonColors(containerColor = palette.brandBase, contentColor = palette.brandContent),
                modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp),
            ) {
                if (entered) {
                    CircularProgressIndicator(Modifier.size(18.dp), color = palette.brandContent, strokeWidth = 2.dp)
                    Spacer(Modifier.width(12.dp))
                }
                Text(if (entered) "Waiting for your passkey…" else "Continue with passkey")
            }
        }
    }
    BoxWithConstraints(Modifier.fillMaxSize().windowInsetsPadding(WindowInsets.safeDrawing).imePadding()) {
        if (maxWidth >= Mosaic.beside && maxWidth > maxHeight) {
            Row(Modifier.fillMaxSize()) {
                Box(Modifier.fillMaxHeight().fillMaxWidth(0.44f).padding(horizontal = 24.dp), contentAlignment = Alignment.Center) { form() }
                Mosaic.Field(Mosaic.wide, Modifier.weight(1f).fillMaxHeight().padding(top = 16.dp, end = 16.dp, bottom = 16.dp).clip(RoundedCornerShape(16.dp)))
            }
        } else {
            Column(Modifier.fillMaxSize()) {
                // The keyboard leaves no room for the mosaic: the form takes the screen while it is up.
                if (WindowInsets.isImeVisible) {
                    Spacer(Modifier.weight(1f))
                } else {
                    Mosaic.Field(Mosaic.phone, Modifier.weight(1f).fillMaxWidth().padding(horizontal = 12.dp).clip(RoundedCornerShape(28.dp)))
                }
                Box(Modifier.fillMaxWidth().padding(start = 24.dp, end = 24.dp, top = 28.dp, bottom = 20.dp), contentAlignment = Alignment.Center) { form() }
            }
        }
    }
}

/**
 * This phone, signed in and not yet added (`docs/spec/sync/keys.yaml`, Approved): its request as a
 * code with its mark in the middle, which a phone that already has the notes reads by camera or by
 * NFC, held back to back. The same mark shows on that phone's sheet; matching them is the check.
 * Shared spaces work meanwhile; a recovery code or the link code adds it here instead.
 */
@Composable
fun LockedScreen(workspace: Workspace) {
    val scope = rememberCoroutineScope()
    var typing by remember { mutableStateOf(false) }
    val request = workspace.keys.value?.request
    Column(Modifier.fillMaxSize().windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Bottom))) {
        Bar(navigation = { Back(workspace) })
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(horizontal = 24.dp)) {
            Text("Add this phone", style = MaterialTheme.typography.headlineLarge, color = MaterialTheme.colorScheme.onSurface)
            Spacer(Modifier.height(12.dp))
            Text(
                "Hold its back against a phone that already opens your sealed spaces, or scan this code with it.",
                style = MaterialTheme.typography.bodyLarge,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Spacer(Modifier.height(40.dp))
            Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
                if (request != null) Qr(request, size = 264.dp, mark = request) else Box(Modifier.height(264.dp)) { Waiting() }
            }
            Spacer(Modifier.height(28.dp))
            Text(
                "The other phone shows this same mark. If they match, it’s this phone.",
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                textAlign = TextAlign.Center,
                modifier = Modifier.fillMaxWidth().padding(horizontal = 24.dp),
            )
        }
        TextButton(onClick = { typing = true }, modifier = Modifier.align(Alignment.CenterHorizontally).padding(bottom = 24.dp)) {
            Text("Use a recovery code", style = MaterialTheme.typography.labelLarge)
        }
    }
    if (typing) {
        CodeDialog(
            title = "Use a recovery code",
            hint = "Type your recovery code, or the code another of your devices shows under Settings, Devices, Add a device, Show a code for it to scan instead.",
            action = "Add",
            close = { typing = false },
        ) { text -> scope.launch { if (workspace.unlock(text)) typing = false } }
    }
}

/** A dialog that reads one code typed by hand. */
@Composable
fun CodeDialog(title: String, hint: String, action: String, close: () -> Unit, submit: (String) -> Unit) {
    var text by remember { mutableStateOf("") }
    AlertDialog(
        onDismissRequest = close,
        title = { Text(title) },
        text = {
            Column {
                Text(hint, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                Spacer(Modifier.height(16.dp))
                TextField(
                    value = text,
                    onValueChange = { text = it },
                    label = { Text("Code") },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Characters, imeAction = ImeAction.Done),
                    keyboardActions = KeyboardActions(onDone = { submit(text) }),
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        },
        confirmButton = { TextButton(onClick = { submit(text) }, enabled = text.isNotBlank()) { Text(action) } },
        dismissButton = { TextButton(onClick = close) { Text("Cancel") } },
    )
}

/** Material's small top app bar: a navigation icon, an optional centred title, and actions, on the screen's own paper. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun Bar(navigation: @Composable () -> Unit, title: String? = null, actions: @Composable RowScope.() -> Unit = {}) {
    CenterAlignedTopAppBar(
        title = {
            if (title != null) Text(title, style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
        },
        navigationIcon = navigation,
        actions = actions,
        windowInsets = WindowInsets.safeDrawing.only(WindowInsetsSides.Top + WindowInsetsSides.Horizontal),
        colors = TopAppBarDefaults.centerAlignedTopAppBarColors(containerColor = MaterialTheme.colorScheme.surface, scrolledContainerColor = MaterialTheme.colorScheme.surface),
    )
}

/** The bar's back arrow. */
@Composable
fun Back(workspace: Workspace) {
    IconButton(onClick = workspace::back) { Glyph(Icon.back, description = "Back") }
}

/** The bar's close, for a screen Material opens as a full-screen dialog. */
@Composable
fun Close(close: () -> Unit) {
    IconButton(onClick = close) { Glyph(Icon.close, description = "Close") }
}

/** A screen's large title, Material's headline large, with the one line under it that needs saying. */
@Composable
fun LargeTitle(text: String, line: String? = null, lead: @Composable (() -> Unit)? = null) {
    Column(Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 12.dp)) {
        Text(text, style = MaterialTheme.typography.headlineLarge, color = MaterialTheme.colorScheme.onSurface)
        if (line != null) {
            Spacer(Modifier.height(6.dp))
            Row(verticalAlignment = Alignment.CenterVertically) {
                lead?.let {
                    it()
                    Spacer(Modifier.width(8.dp))
                }
                Text(line, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
    }
}
