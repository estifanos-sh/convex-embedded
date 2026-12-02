package dev.convex.embedded.notes

import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Snackbar
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.SnackbarResult
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.VerticalDivider
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch

/** The app: sign-in until a name is given, then the workspace shell. */
@Composable
fun NotesScreen(app: AppModel) {
    NotesTheme(dark = app.dark ?: isSystemInDarkTheme()) {
        Surface(color = palette.backgroundPrimary, modifier = Modifier.fillMaxSize()) {
            val workspace = app.workspace
            when {
                workspace != null -> Shell(workspace)
                app.restoring -> Waiting()
                else -> SignInScreen(app)
            }
        }
    }
}

/**
 * The workspace's shell (§8.2): wide, the sidebar, the canvas on `background.secondary` and the
 * inspector beside it; compact, a list-detail stack whose root is the sidebar's content. Notices
 * (a refused write, a moved page) show as one Snackbar.
 */
@Composable
fun Shell(workspace: Workspace) {
    val snackbar = remember { SnackbarHostState() }
    LaunchedEffect(workspace.notice) {
        val notice = workspace.notice ?: return@LaunchedEffect
        val result = snackbar.showSnackbar(notice.message, actionLabel = notice.action, duration = if (notice.action != null) SnackbarDuration.Long else SnackbarDuration.Short)
        if (result == SnackbarResult.ActionPerformed) notice.run?.invoke()
        if (workspace.notice == notice) workspace.notice = null
    }
    BackHandler(enabled = workspace.stack.isNotEmpty()) { workspace.back() }
    BoxWithConstraints(Modifier.fillMaxSize()) {
        val wide = maxWidth >= 840.dp
        if (wide) {
            Row(Modifier.fillMaxSize().background(palette.backgroundPrimary)) {
                Sidebar(workspace, Modifier.width(Theme.layoutSidebar).fillMaxHeight().windowInsetsPadding(WindowInsets.safeDrawing))
                VerticalDivider(color = palette.lineWhisper)
                Box(Modifier.weight(1f).fillMaxHeight().background(palette.backgroundSecondary)) {
                    Canvas(workspace, wide = true)
                }
                val route = workspace.route
                val page = (route as? Route.Page)?.let { workspace.page(it.id, it.space) }
                if (page?.panel != null) {
                    VerticalDivider(color = palette.lineWhisper)
                    Inspector(workspace, page, Modifier.width(Theme.layoutInspector).fillMaxHeight().windowInsetsPadding(WindowInsets.safeDrawing))
                }
            }
        } else {
            AnimatedContent(
                workspace.route,
                transitionSpec = { fadeIn(tween(Theme.motionStandard)) togetherWith fadeOut(tween(Theme.motionQuick)) },
                label = "route",
            ) { route ->
                if (route == Route.Home) {
                    Sidebar(workspace, Modifier.fillMaxSize().windowInsetsPadding(WindowInsets.safeDrawing), compact = true)
                } else {
                    Canvas(workspace, wide = false)
                }
            }
        }
        SnackbarHost(snackbar, Modifier.align(Alignment.BottomCenter).windowInsetsPadding(WindowInsets.safeDrawing).imePadding().padding(bottom = 72.dp)) { data ->
            val refused = workspace.notice?.refused == true
            Snackbar(
                data,
                shape = RoundedCornerShape(Theme.radiusSmall),
                containerColor = palette.contentPrimary,
                contentColor = palette.backgroundPrimary,
                actionColor = if (refused) palette.statusBackgroundRejected else palette.backgroundSelected,
            )
        }
    }
}

/** The main pane: the screen at the top of the stack. */
@Composable
private fun Canvas(workspace: Workspace, wide: Boolean) {
    when (val route = workspace.route) {
        Route.Home -> if (workspace.locked) LockedScreen(workspace, wide) else Home(workspace)
        is Route.Page -> PageScreen(workspace, workspace.page(route.id, route.space), wide)
        Route.Search -> SearchScreen(workspace, wide)
        Route.Trash -> TrashScreen(workspace, wide)
        Route.Settings -> SettingsScreen(workspace, wide)
        Route.Locked -> LockedScreen(workspace, wide)
    }
}

@Composable
private fun Home(workspace: Workspace) {
    val scope = rememberCoroutineScope()
    val first = workspace.spaces.results.firstOrNull()
    Empty(
        Icon.page,
        "No page open",
        "Pick a page in the sidebar, or start a new one.",
        action = first?.let { entry -> "New page" to { scope.launch { workspace.createPage(entry.space.id, null, replace = true) } } },
    )
}

/**
 * The demo's sign-in by name (`demos/notes/lib/signin.ts`): a name, not an account. A second
 * device signing in under a name already used is locked until one of that name's devices adds it.
 */
@Composable
fun SignInScreen(app: AppModel) {
    val scope = rememberCoroutineScope()
    var name by remember { mutableStateOf("") }
    val submit = { if (name.isNotBlank()) scope.launch { app.signIn(name.trim()) } }
    Box(Modifier.fillMaxSize().windowInsetsPadding(WindowInsets.safeDrawing).imePadding().padding(Theme.spaceXxl), contentAlignment = Alignment.Center) {
        Column(Modifier.widthIn(max = 380.dp), horizontalAlignment = Alignment.CenterHorizontally) {
            Glyph(Icon.page, size = 48.dp, tint = palette.accentBase)
            Spacer(Modifier.height(Theme.spaceLg))
            Text("Notes", style = Type.display, color = palette.contentPrimary)
            Spacer(Modifier.height(Theme.spaceSm))
            Text(
                "Pages that work offline, sync when they can, and stay private when you want them to.",
                style = Type.body,
                color = palette.contentSecondary,
                textAlign = TextAlign.Center,
            )
            Spacer(Modifier.height(Theme.spaceXxxl))
            OutlinedTextField(
                value = name,
                onValueChange = { name = it },
                label = { Text("Your name") },
                singleLine = true,
                keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Words, imeAction = ImeAction.Go),
                keyboardActions = KeyboardActions(onGo = { submit() }),
                modifier = Modifier.fillMaxWidth(),
            )
            Spacer(Modifier.height(Theme.spaceLg))
            Primary("Continue", { submit() }, Modifier.fillMaxWidth().height(Theme.layoutTouchAndroid), enabled = name.isNotBlank() && !app.signing)
            app.signFailure?.let {
                Spacer(Modifier.height(Theme.spaceMd))
                ErrorBanner(it)
            }
            Spacer(Modifier.height(Theme.spaceLg))
            Text(
                "Use the same name on another device to add it to your account.",
                style = Type.footnote,
                color = palette.contentTertiary,
                textAlign = TextAlign.Center,
            )
        }
    }
}

/**
 * A locked device (§8.2, the tap-approval design’s §2.2): this device's request as a code the other
 * device scans, and the two ways to read the account's link code here instead. Shared spaces stay
 * usable behind it; only private content waits.
 */
@Composable
fun LockedScreen(workspace: Workspace, wide: Boolean) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var typing by remember { mutableStateOf(false) }
    val request = workspace.keys.value?.request
    Column(Modifier.fillMaxSize()) {
        if (!wide) Bar(workspace, title = "")
        Box(Modifier.fillMaxSize().padding(Theme.spaceXxl), contentAlignment = Alignment.Center) {
            Column(Modifier.widthIn(max = 420.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                Glyph(Icon.sealed, size = 48.dp, tint = palette.statusSealed)
                Spacer(Modifier.height(Theme.spaceLg))
                Text("This device is locked", style = Type.title, color = palette.contentPrimary)
                Spacer(Modifier.height(Theme.spaceSm))
                Text(
                    "Your shared spaces work as usual. To read private spaces, add this device from one you already use.",
                    style = Type.body,
                    color = palette.contentSecondary,
                    textAlign = TextAlign.Center,
                )
                if (request != null) {
                    Spacer(Modifier.height(Theme.spaceXxl))
                    Qr(request)
                    Spacer(Modifier.height(Theme.spaceMd))
                    Text("Add this device from your other phone", style = Type.label, color = palette.contentSecondary)
                }
                Spacer(Modifier.height(Theme.spaceXxl))
                Row(horizontalArrangement = Arrangement.spacedBy(Theme.spaceMd)) {
                    Primary("Scan code", {
                        scan(context, { text -> scope.launch { workspace.unlock(text) } }) { workspace.notice = Notice(it) }
                    }, icon = Icon.scanCode)
                    OutlinedButton(onClick = { typing = true }, shape = RoundedCornerShape(Theme.radiusSmall)) {
                        Text("Type code", style = Type.label, color = palette.contentPrimary)
                    }
                }
                Spacer(Modifier.height(Theme.spaceXxl))
                Text("Lost every device? Use your recovery code.", style = Type.footnote, color = palette.contentTertiary)
            }
        }
    }
    if (typing) CodeDialog(title = "Type code", hint = "The code from your other device, or your recovery code", close = { typing = false }) { text ->
        scope.launch { if (workspace.unlock(text)) typing = false }
    }
}

/** A dialog that reads one code typed by hand. */
@Composable
fun CodeDialog(title: String, hint: String, close: () -> Unit, submit: (String) -> Unit) {
    var text by remember { mutableStateOf("") }
    androidx.compose.material3.AlertDialog(
        onDismissRequest = close,
        title = { Text(title, style = Type.title) },
        text = {
            Column {
                Text(hint, style = Type.body, color = palette.contentSecondary)
                Spacer(Modifier.height(Theme.spaceMd))
                OutlinedTextField(
                    value = text,
                    onValueChange = { text = it },
                    singleLine = true,
                    textStyle = Type.mono,
                    keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Characters, imeAction = ImeAction.Done),
                    keyboardActions = KeyboardActions(onDone = { submit(text) }),
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        },
        confirmButton = { TextButton(onClick = { submit(text) }, enabled = text.isNotBlank()) { Text("Unlock") } },
        dismissButton = { TextButton(onClick = close) { Text("Cancel") } },
    )
}

/** A compact screen's top bar: back, a title, and its actions. */
@Composable
fun Bar(workspace: Workspace, title: String, actions: @Composable () -> Unit = {}) {
    Row(
        Modifier.fillMaxWidth().windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Top + WindowInsetsSides.Horizontal)).height(56.dp).padding(horizontal = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        androidx.compose.material3.IconButton(onClick = workspace::back) {
            Glyph(Icon.back, description = "Back", tint = palette.contentPrimary)
        }
        Text(title, style = Type.headline, color = palette.contentPrimary, maxLines = 1, modifier = Modifier.weight(1f).padding(start = 4.dp))
        actions()
    }
}
