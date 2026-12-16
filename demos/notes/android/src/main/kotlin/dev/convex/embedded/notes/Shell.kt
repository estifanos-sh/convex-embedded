package dev.convex.embedded.notes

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
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Snackbar
import androidx.compose.material3.SnackbarData
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.SnackbarResult
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.TopAppBarScrollBehavior
import androidx.compose.material3.VerticalDivider
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.launch

@Composable
fun NotesScreen(viewModel: NotesViewModel) {
    val appearance by viewModel.appearance.collectAsStateWithLifecycle()
    val auth by viewModel.auth.collectAsStateWithLifecycle()
    val dark = when (appearance) {
        Appearance.System -> isSystemInDarkTheme()
        Appearance.Light -> false
        Appearance.Dark -> true
    }
    NotesTheme(dark = dark) {
        Surface(color = MaterialTheme.colorScheme.surface, modifier = Modifier.fillMaxSize()) {
            when (val phase = auth) {
                is AuthPhase.SignedIn -> Shell(phase.workspace)
                is AuthPhase.Remembered -> Waiting()
                is AuthPhase.SignedOut,
                is AuthPhase.SignInFailed,
                is AuthPhase.SigningIn,
                is AuthPhase.SigningOut,
                -> SignInScreen(viewModel, phase)
            }
        }
    }
}

@Composable
fun Shell(workspace: Workspace) {
    val scope = rememberCoroutineScope()
    val snackbar = remember { SnackbarHostState() }
    val windows = remember { NoticeWindows(snackbar) }
    val stack by workspace.stack.collectAsStateWithLifecycle()
    val route by workspace.route.collectAsStateWithLifecycle()
    val notice by workspace.notice.collectAsStateWithLifecycle()
    val overlay by workspace.overlay.collectAsStateWithLifecycle()
    val sync by workspace.sync.collectAsStateWithLifecycle()

    LaunchedEffect(notice?.id, windows.top) {
        val current = notice ?: return@LaunchedEffect
        val duration = when {
            current.lasting -> SnackbarDuration.Indefinite
            current.action != null -> SnackbarDuration.Long
            else -> SnackbarDuration.Short
        }
        val result = windows.top.showSnackbar(current.message, actionLabel = current.action?.label, duration = duration)
        if (result == SnackbarResult.ActionPerformed) current.action?.run?.invoke()
        workspace.dismissNotice(current.id)
    }

    BackHandler(enabled = stack.isNotEmpty()) { workspace.back() }

    CompositionLocalProvider(LocalNoticeWindows provides windows) {
        BoxWithConstraints(Modifier.fillMaxSize()) {
            if (maxWidth >= 840.dp) {
                Row(Modifier.fillMaxSize()) {
                    Box(Modifier.width(380.dp).fillMaxHeight()) { HomeScreen(workspace) }
                    VerticalDivider(color = MaterialTheme.colorScheme.outlineVariant)
                    Box(Modifier.weight(1f).fillMaxHeight()) {
                        if (route != Route.Home) Screen(workspace, route)
                    }
                }
            } else {
                AnimatedContent(
                    targetState = route,
                    transitionSpec = { fadeIn(tween(Theme.motionStandard)) togetherWith fadeOut(tween(Theme.motionQuick)) },
                    label = "route",
                ) { current -> Screen(workspace, current) }
            }
            val clear = if (route is Route.Home || route is Route.Space) 88.dp else 16.dp
            SnackbarHost(
                snackbar,
                Modifier
                    .align(Alignment.BottomCenter)
                    .windowInsetsPadding(WindowInsets.safeDrawing)
                    .imePadding()
                    .padding(bottom = clear),
            ) { data -> NoticeBar(data) }
        }

        when (val modal = overlay) {
            WorkspaceOverlay.None -> Unit
            is WorkspaceOverlay.NewSpace -> NewSpaceDialog(workspace, modal)
            is WorkspaceOverlay.ShareSpace -> ShareDialog(workspace, modal.space) { workspace.closeOverlay() }
            is WorkspaceOverlay.ConfirmDeleteSpace -> AlertDialog(
                onDismissRequest = workspace::closeOverlay,
                title = { Text("Delete ${modal.name}?") },
                text = { Text("Every page in this space will be deleted for all members. This can’t be undone.") },
                confirmButton = {
                    TextButton(onClick = { scope.launch { workspace.deleteSpace(modal.space) } }) {
                        Text("Delete", color = MaterialTheme.colorScheme.error)
                    }
                },
                dismissButton = { TextButton(onClick = workspace::closeOverlay) { Text("Cancel") } },
            )
            WorkspaceOverlay.AddDevice -> AddDeviceSheet(workspace) { workspace.closeOverlay() }
            is WorkspaceOverlay.ApproveDevice -> ApproveSheet(workspace, modal.request) { workspace.closeOverlay() }
            WorkspaceOverlay.SyncStopped -> {
                // The dialog says the sync state as it is now, and goes once sync no longer stops.
                val stopped = sync as? SyncState.Stopped
                if (stopped == null) {
                    LaunchedEffect(Unit) { workspace.closeOverlay() }
                } else {
                    StoppedDialog(stopped.failure, stopped.unsent) { workspace.closeOverlay() }
                }
            }
        }
    }
}

/**
 * The snackbar hosts a notice can draw in, the shell's first: a dialog's own window draws over the
 * shell's, so a notice draws in the topmost window open, never beneath it.
 */
class NoticeWindows(shell: SnackbarHostState) {
    private val hosts = mutableStateListOf(shell)

    val top: SnackbarHostState
        get() = hosts.last()

    fun open(host: SnackbarHostState) {
        hosts.add(host)
    }

    fun close(host: SnackbarHostState) {
        hosts.remove(host)
    }
}

private val LocalNoticeWindows = staticCompositionLocalOf<NoticeWindows?> { null }

/** The workspace's notices, drawn in the window this is composed in while it is open (NoticeWindows). */
@Composable
fun NoticeHost(modifier: Modifier = Modifier) {
    val host = remember { SnackbarHostState() }
    val windows = LocalNoticeWindows.current
    DisposableEffect(windows, host) {
        windows?.open(host)
        onDispose { windows?.close(host) }
    }
    SnackbarHost(host, modifier) { data -> NoticeBar(data) }
}

@Composable
private fun NoticeBar(data: SnackbarData) {
    Snackbar(data, actionColor = MaterialTheme.colorScheme.inversePrimary)
}

@Composable
private fun Screen(workspace: Workspace, route: Route) {
    when (route) {
        Route.Home -> HomeScreen(workspace)
        is Route.Space -> SpaceScreen(workspace, route.id)
        is Route.Page -> PageHost(workspace, route.id, route.space) { page -> PageScreen(workspace, page) }
        is Route.History -> PageHost(workspace, route.id, route.space) { page -> HistoryScreen(workspace, page, route.preview) }
        is Route.Search -> SearchScreen(workspace, route.model)
        is Route.Trash -> TrashScreen(workspace, route.model)
        Route.Devices -> DevicesScreen(workspace)
        Route.Locked -> LockedScreen(workspace)
        is Route.Join -> JoinScreen(workspace, route.model)
    }
}

@Composable
private fun PageHost(
    workspace: Workspace,
    id: PageId,
    space: SpaceId,
    content: @Composable (PageModel) -> Unit,
) {
    val spacesState by workspace.spaces.state.collectAsStateWithLifecycle()
    val heldState by workspace.space(space).heldFlow().collectAsStateWithLifecycle()
    val page = remember(id, space, spacesState, heldState) { workspace.page(id, space) }
    if (page != null) content(page) else Waiting()
}

@Composable
fun SignInScreen(viewModel: NotesViewModel, phase: AuthPhase) {
    val activity = LocalContext.current
    val name = when (phase) {
        is AuthPhase.SignedOut -> phase.draftName
        is AuthPhase.SignInFailed -> phase.draftName
        is AuthPhase.SigningIn -> phase.asked.draft
        else -> ""
    }
    val busy = phase is AuthPhase.SigningIn || phase is AuthPhase.SigningOut
    val failure = when (phase) {
        is AuthPhase.SignInFailed -> phase.failure
        else -> null
    }
    // Whether the form shows Create account's name field rather than the passkey sign-in.
    var creating by rememberSaveable { mutableStateOf(false) }
    val nameFocus = remember { FocusRequester() }
    LaunchedEffect(creating) {
        if (creating) nameFocus.requestFocus()
    }
    val submit = { if (creating) viewModel.submitCreate(activity) else viewModel.signInWithPasskey(activity) }
    val form = @Composable {
        Column(
            Modifier.widthIn(max = 380.dp).fillMaxWidth(),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            if (creating) {
                OutlinedTextField(
                    value = name,
                    onValueChange = viewModel::updateSignInName,
                    placeholder = { Text("Username") },
                    singleLine = true,
                    enabled = !busy,
                    isError = failure != null,
                    shape = MaterialTheme.shapes.medium,
                    keyboardOptions = KeyboardOptions(
                        capitalization = KeyboardCapitalization.None,
                        autoCorrectEnabled = false,
                        keyboardType = KeyboardType.Ascii,
                        imeAction = ImeAction.Go,
                    ),
                    keyboardActions = KeyboardActions(onGo = { submit() }),
                    modifier = Modifier.fillMaxWidth().focusRequester(nameFocus),
                )
            }
            failure?.let { err ->
                Column(Modifier.padding(horizontal = 4.dp)) {
                    Text(err.message, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodySmall)
                    if (err is Failure.Unsaid) Details(err.code)
                }
            }
            Button(
                onClick = submit,
                enabled = !busy && (!creating || name.isNotBlank()),
                shape = MaterialTheme.shapes.medium,
                colors = ButtonDefaults.buttonColors(
                    containerColor = palette.brandBase,
                    contentColor = palette.brandContent,
                    disabledContainerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
                    disabledContentColor = MaterialTheme.colorScheme.onSurfaceVariant,
                ),
                modifier = Modifier.fillMaxWidth().heightIn(min = 52.dp),
            ) {
                // The label keeps its place while busy, so the button never changes size.
                Box(contentAlignment = Alignment.Center) {
                    Text(
                        if (creating) "Create account" else "Sign in with passkey",
                        style = MaterialTheme.typography.titleSmall,
                        modifier = Modifier.alpha(if (busy) 0f else 1f),
                    )
                    if (busy) {
                        CircularProgressIndicator(
                            Modifier.size(18.dp),
                            color = palette.brandContent,
                            strokeWidth = 2.dp,
                        )
                    }
                }
            }
            TextButton(
                onClick = { creating = !creating },
                enabled = !busy,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text(if (creating) "I have a passkey" else "Create account")
            }
        }
    }

    BoxWithConstraints(
        Modifier
            .fillMaxSize()
            .windowInsetsPadding(WindowInsets.safeDrawing)
            .imePadding(),
    ) {
        if (maxWidth >= Mosaic.beside && maxWidth > maxHeight) {
            Row(Modifier.fillMaxSize().padding(16.dp), horizontalArrangement = Arrangement.spacedBy(24.dp)) {
                Box(
                    Modifier.fillMaxHeight().fillMaxWidth(0.44f).padding(horizontal = 16.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    form()
                }
                Mosaic.Field(
                    Mosaic.wide,
                    Modifier.weight(1f).fillMaxHeight().clip(RoundedCornerShape(20.dp)),
                )
            }
        } else {
            Column(Modifier.fillMaxSize().padding(horizontal = 16.dp, vertical = 12.dp)) {
                Mosaic.Field(
                    Mosaic.phone,
                    Modifier
                        .weight(1f)
                        .heightIn(min = 72.dp)
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(24.dp)),
                )
                Box(
                    Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 4.dp)
                        .padding(top = 20.dp, bottom = 8.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    form()
                }
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun LockedScreen(workspace: Workspace) {
    val scope = rememberCoroutineScope()
    var typing by remember { mutableStateOf(false) }
    val keysState by workspace.keys.state.collectAsStateWithLifecycle()
    val request = keysState.valueOrNull?.request
    val saved = keysState.valueOrNull?.takeIf { it.kind == LockKind.Locked }?.recovery

    Column(
        Modifier
            .fillMaxSize()
            .windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Bottom)),
    ) {
        AppTopBar(navigation = { Back(workspace) }, title = "Add this phone")
        Column(
            Modifier
                .weight(1f)
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 24.dp, vertical = 12.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Text(
                "Hold this phone against one that already opens your sealed spaces, or scan this code with it.",
                style = MaterialTheme.typography.bodyLarge,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.fillMaxWidth(),
            )
            Spacer(Modifier.height(32.dp))
            if (request != null) {
                Qr(request, size = 256.dp, mark = request)
            } else {
                Box(Modifier.height(256.dp)) { Waiting() }
            }
            Spacer(Modifier.height(20.dp))
            Text(
                "Confirm the mark matches on the other phone.",
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                textAlign = TextAlign.Center,
                modifier = Modifier.fillMaxWidth(),
            )
        }
        // The code this phone's synced slot holds for its account (docs/spec/sync/keys.yaml, Recovery).
        if (saved != null) {
            TextButton(
                onClick = { scope.launch { workspace.unlock(saved) } },
                modifier = Modifier.align(Alignment.CenterHorizontally),
            ) {
                Text("Use saved recovery code", style = MaterialTheme.typography.labelLarge)
            }
        }
        TextButton(
            onClick = { typing = true },
            modifier = Modifier.align(Alignment.CenterHorizontally).padding(bottom = 16.dp),
        ) {
            Text("Use a recovery code", style = MaterialTheme.typography.labelLarge)
        }
    }

    if (typing) {
        CodeDialog(
            title = "Use a recovery code",
            hint = "Enter your 26-character recovery or link code.",
            action = "Add",
            close = { typing = false },
        ) { text ->
            scope.launch { if (workspace.unlock(text)) typing = false }
        }
    }
}

@Composable
fun CodeDialog(
    title: String,
    hint: String,
    action: String,
    close: () -> Unit,
    placeholder: String = "Code",
    keyboard: KeyboardType = KeyboardType.Text,
    refusal: String? = null,
    busy: Boolean = false,
    edited: () -> Unit = {},
    submit: (String) -> Unit,
) {
    var text by remember { mutableStateOf("") }
    AlertDialog(
        onDismissRequest = close,
        title = { Text(title) },
        text = {
            Column {
                Text(hint, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                Spacer(Modifier.height(16.dp))
                OutlinedTextField(
                    value = text,
                    onValueChange = {
                        text = it
                        edited()
                    },
                    placeholder = { Text(placeholder) },
                    isError = refusal != null,
                    supportingText = refusal?.let { { Text(it) } },
                    singleLine = true,
                    shape = MaterialTheme.shapes.medium,
                    keyboardOptions = KeyboardOptions(
                        capitalization = KeyboardCapitalization.Characters,
                        keyboardType = keyboard,
                        imeAction = ImeAction.Done,
                    ),
                    keyboardActions = KeyboardActions(onDone = { if (text.isNotBlank() && !busy) submit(text) }),
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        },
        confirmButton = {
            TextButton(onClick = { submit(text) }, enabled = text.isNotBlank() && !busy) { Text(action) }
        },
        dismissButton = { TextButton(onClick = close) { Text("Cancel") } },
    )
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun AppTopBar(
    navigation: @Composable () -> Unit,
    title: String? = null,
    leadingTitleIcon: Icon? = null,
    scrollBehavior: TopAppBarScrollBehavior? = null,
    actions: @Composable RowScope.() -> Unit = {},
) {
    TopAppBar(
        title = {
            if (title != null) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    if (leadingTitleIcon != null) {
                        Glyph(
                            leadingTitleIcon,
                            size = 18.dp,
                            tint = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    Text(
                        title,
                        style = MaterialTheme.typography.titleLarge,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        },
        navigationIcon = navigation,
        actions = actions,
        scrollBehavior = scrollBehavior,
        windowInsets = WindowInsets.safeDrawing.only(WindowInsetsSides.Top + WindowInsetsSides.Horizontal),
        colors = TopAppBarDefaults.topAppBarColors(
            containerColor = MaterialTheme.colorScheme.surface,
            scrolledContainerColor = MaterialTheme.colorScheme.surfaceContainer,
        ),
    )
}

@Composable
fun Back(workspace: Workspace) {
    IconButton(onClick = workspace::back) { Glyph(Icon.back, description = "Back") }
}

@Composable
fun Close(close: () -> Unit) {
    IconButton(onClick = close) { Glyph(Icon.close, description = "Close") }
}
