package dev.convex.embedded.notes

import androidx.compose.foundation.background
import androidx.compose.foundation.border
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
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.convex.android.EmbeddedErrorCode
import dev.convex.android.PeerMember
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch

private val LINK = BuildConfig.LINK_ORIGIN.substringAfter("://")

private fun shareRefusal(error: Throwable): Minted =
    when (codeOf(error)) {
        EmbeddedErrorCode.UNHELD, EmbeddedErrorCode.OFFLINE -> Minted.Offline
        EmbeddedErrorCode.INVALID_ARGUMENT ->
            Minted.Failed(Failure.Said("Sample spaces don’t carry invite keys. Create a space with New space to share."))
        else -> Minted.Failed(explain(error))
    }

private fun joinRefusal(error: Throwable): Failure =
    when {
        codeOf(error) == EmbeddedErrorCode.UNHELD || codeOf(error) == EmbeddedErrorCode.OFFLINE ->
            Failure.Said("You’re offline. Join once you’re back online.")
        codeOf(error) == EmbeddedErrorCode.INVALID_ARGUMENT || appCode(error) == "NOT_FOUND" ->
            Failure.Said("Someone else joined with this link, or it was turned off.")
        else -> explain(error)
    }

private sealed interface ShareSubscreen {
    data class Members(val role: MemberRole = MemberRole.Editor, val minted: Minted = Minted.None) : ShareSubscreen

    data object VerifyCodes : ShareSubscreen
}

private sealed interface Minted {
    data object None : Minted

    data object Asked : Minted

    data class Shown(val link: String, val role: MemberRole) : Minted

    /** Refused for want of the deployment: said while the device is offline, gone once it is back. */
    data object Offline : Minted

    data class Failed(val failure: Failure) : Minted
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ShareDialog(workspace: Workspace, space: SpaceId, close: () -> Unit) {
    val scope = rememberCoroutineScope()
    val spacesState by workspace.spaces.state.collectAsStateWithLifecycle()
    val heldState by workspace.space(space).heldFlow().collectAsStateWithLifecycle()
    val entry = remember(spacesState, heldState, space) {
        spacesState.valueOrNull.orEmpty().firstOrNull { it.space.id == space } ?: heldState.valueOrNull
    }
    val owner = entry?.member?.role?.isOwner == true
    val isPrivate = entry?.space?.isPrivate == true

    val members = remember(space) {
        workspace.client.live<List<MemberRow>>(
            workspace.scope,
            "members:list",
            mapOf("space" to space.raw),
        )
    }
    DisposableEffect(members) { onDispose { members.close() } }
    val membersState by members.state.collectAsStateWithLifecycle()
    val refused = remember(space) {
        workspace.client.live<RefusedMember?>(workspace.scope, "members:refused", mapOf("space" to space.raw))
    }
    DisposableEffect(refused) { onDispose { refused.close() } }
    val refusedState by refused.state.collectAsStateWithLifecycle()
    val offline by remember(workspace) {
        workspace.sync.map { it.isOffline }.distinctUntilChanged()
    }.collectAsStateWithLifecycle(initialValue = workspace.sync.value.isOffline)

    val links = remember(space, owner) {
        if (owner) {
            workspace.client.pages<InviteRow>(
                workspace.scope,
                "invites:list",
                mapOf("space" to space.raw),
                numItems = 16.0,
            ) { it.id.raw }
        } else {
            null
        }
    }
    DisposableEffect(links) { onDispose { links?.close() } }
    val linksState = links?.state?.collectAsStateWithLifecycle()?.value

    var subscreen by remember { mutableStateOf<ShareSubscreen>(ShareSubscreen.Members()) }
    val keysState by workspace.keys.state.collectAsStateWithLifecycle()
    val unverified = remember(keysState) {
        keysState.valueOrNull?.unverified?.associate { it.user to it.kind } ?: emptyMap()
    }
    val itemColors = ListItemDefaults.colors(containerColor = MaterialTheme.colorScheme.surfaceContainerLow)

    Dialog(
        onDismissRequest = close,
        properties = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false),
    ) {
        Box(Modifier.fillMaxSize()) {
            Surface(color = MaterialTheme.colorScheme.surface, modifier = Modifier.fillMaxSize()) {
                val current = when (val view = subscreen) {
                    is ShareSubscreen.VerifyCodes -> {
                        Verify(workspace) { subscreen = ShareSubscreen.Members() }
                        return@Surface
                    }
                    is ShareSubscreen.Members -> view
                }
                val shareLink = {
                    val chosenRole = current.role
                    subscreen = current.copy(minted = Minted.Asked)
                    scope.launch {
                        val result = try {
                            Minted.Shown(workspace.invite(space, chosenRole), chosenRole)
                        } catch (error: CancellationException) {
                            throw error
                        } catch (error: Exception) {
                            shareRefusal(error)
                        }
                        val now = subscreen
                        if (now is ShareSubscreen.Members) subscreen = now.copy(minted = result)
                    }
                    Unit
                }

                Column(Modifier.fillMaxSize()) {
                    AppTopBar(
                        navigation = { Close(close) },
                        title = entry?.let(workspace::name)?.ifEmpty { null } ?: "Members",
                    )
                    LazyColumn(
                        Modifier.weight(1f).windowInsetsPadding(WindowInsets.navigationBars),
                        contentPadding = PaddingValues(bottom = 24.dp),
                    ) {
                        item(key = "members-header") { SectionLabel("Members") }
                        (refusedState as? QueryState.Failed)?.let { failed ->
                            item(key = "refused-failed") {
                                Empty("Refused changes didn’t load", failed.failure, action = "Try again" to refused::reopen)
                            }
                        }
                        refusedState.valueOrNull?.let { kept ->
                            item(key = "refused") {
                                NoticeCard(
                                    title = "Your change wasn’t saved",
                                    line = kept.revision.reason(),
                                    code = kept.revision.unexplained(),
                                    action = "OK" to {
                                        scope.launch {
                                            workspace.run(
                                                "members:dismiss",
                                                mapOf("id" to kept.member.raw, "revId" to kept.revision.revId.raw),
                                            )
                                        }
                                    },
                                )
                            }
                        }
                        if (membersState is QueryState.Asked) {
                            item(key = "loading") { Box(Modifier.fillMaxWidth().height(96.dp)) { Waiting() } }
                        } else if (membersState.valueOrNull.orEmpty().isNotEmpty()) {
                            item(key = "members-card") {
                                SectionCard {
                                    membersState.valueOrNull.orEmpty().forEachIndexed { index, member ->
                                        if (index > 0) {
                                            HorizontalDivider(
                                                Modifier.padding(start = 68.dp, end = 16.dp),
                                                thickness = 0.5.dp,
                                                color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f),
                                            )
                                        }
                                        val you = member.user == workspace.user
                                        val notVerified = if (isPrivate && !you) unverified[member.user] else null
                                        ListItem(
                                            content = {
                                                Text(
                                                    if (you) "You" else member.name,
                                                    maxLines = 1,
                                                    overflow = TextOverflow.Ellipsis,
                                                )
                                            },
                                            supportingContent = {
                                                Text(
                                                    when (notVerified) {
                                                        UnverifiedKind.Unpinned -> "Not verified yet · check codes"
                                                        UnverifiedKind.Changed -> "Key changed · check codes again"
                                                        null -> if (isPrivate && !you) "${member.role.label} · Verified" else member.role.label
                                                    },
                                                    color = if (notVerified != null) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant,
                                                )
                                            },
                                            leadingContent = { PersonMark(member.user, member.name, 38.dp) },
                                            trailingContent = if (owner && !you) {
                                                {
                                                    RoleMenu(
                                                        role = member.role,
                                                        roles = MemberRole.entries,
                                                        remove = {
                                                            scope.launch {
                                                                workspace.run("members:remove", mapOf("id" to member.id.raw))
                                                            }
                                                        },
                                                    ) { next ->
                                                        scope.launch {
                                                            workspace.run("members:update", mapOf("id" to member.id.raw, "role" to next.wire))
                                                        }
                                                    }
                                                }
                                            } else {
                                                null
                                            },
                                            colors = itemColors,
                                        )
                                    }
                                }
                            }
                        }
                        if (isPrivate) {
                            item(key = "verify") {
                                TextButton(
                                    onClick = { subscreen = ShareSubscreen.VerifyCodes },
                                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 4.dp),
                                ) {
                                    Text("Check codes in person")
                                }
                            }
                        }
                        if (links != null) {
                            item(key = "invite-header") { SectionLabel("Invite link") }
                            item(key = "invite-card") {
                                SectionCard {
                                    ListItem(
                                        content = { Text("Joins as") },
                                        supportingContent = if (LINK.isEmpty()) null else ({ Text("$LINK/join", maxLines = 1, overflow = TextOverflow.Ellipsis) }),
                                        trailingContent = {
                                            RoleMenu(current.role, MemberRole.inviteRoles) { chosen ->
                                                subscreen = current.copy(role = chosen)
                                            }
                                        },
                                        colors = itemColors,
                                    )
                                    Column(Modifier.padding(horizontal = 16.dp, vertical = 12.dp)) {
                                        Primary(
                                            "Share one-time link",
                                            shareLink,
                                            Modifier.fillMaxWidth(),
                                            enabled = current.minted != Minted.Asked && LINK.isNotEmpty(),
                                        )
                                        when (val minted = current.minted) {
                                            is Minted.Failed -> ErrorText(minted.failure, Modifier.padding(top = 12.dp))
                                            Minted.Offline -> if (offline) {
                                                ErrorText(
                                                    Failure.Said("You’re offline. Share a link once you’re back online."),
                                                    Modifier.padding(top = 12.dp),
                                                )
                                            }
                                            Minted.None, Minted.Asked, is Minted.Shown -> Unit
                                        }
                                    }
                                }
                            }
                            val shown = current.minted as? Minted.Shown
                            if (shown != null) {
                                item(key = "scan") {
                                    SectionLabel("Scan to join")
                                    Box(Modifier.fillMaxWidth().padding(vertical = 8.dp), contentAlignment = Alignment.Center) {
                                        Qr(shown.link, size = 220.dp)
                                    }
                                }
                            }
                            val activeLinks = linksState?.items.orEmpty()
                            if (activeLinks.isNotEmpty()) {
                                item(key = "open-header") { SectionLabel("Active links") }
                                item(key = "open-card") {
                                    SectionCard {
                                        activeLinks.forEachIndexed { index, link ->
                                            if (index > 0) {
                                                HorizontalDivider(
                                                    Modifier.padding(horizontal = 16.dp),
                                                    thickness = 0.5.dp,
                                                    color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f),
                                                )
                                            }
                                            ListItem(
                                                content = { Text("${link.role.label} link") },
                                                supportingContent = { Text("Created ${relative(link.created)}") },
                                                trailingContent = {
                                                    TextButton(
                                                        onClick = {
                                                            scope.launch {
                                                                try {
                                                                    workspace.client.mutation("invites:remove", mapOf("id" to link.id.raw))
                                                                } catch (error: CancellationException) {
                                                                    throw error
                                                                } catch (error: Exception) {
                                                                    val now = subscreen
                                                                    if (now is ShareSubscreen.Members) {
                                                                        subscreen = now.copy(minted = Minted.Failed(explain(error)))
                                                                    }
                                                                }
                                                            }
                                                        },
                                                    ) {
                                                        Text("Revoke")
                                                    }
                                                },
                                                colors = itemColors,
                                            )
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            NoticeHost(
                Modifier
                    .align(Alignment.BottomCenter)
                    .windowInsetsPadding(WindowInsets.safeDrawing)
                    .imePadding()
                    .padding(bottom = 16.dp),
            )
        }
    }
}

@Composable
private fun RoleMenu(
    role: MemberRole,
    roles: List<MemberRole>,
    remove: (() -> Unit)? = null,
    change: (MemberRole) -> Unit,
) {
    var open by remember { mutableStateOf(false) }
    Box {
        OutlinedButton(
            onClick = { open = true },
            shape = MaterialTheme.shapes.small,
            contentPadding = PaddingValues(start = 12.dp, end = 8.dp),
            modifier = Modifier.heightIn(min = 34.dp),
        ) {
            Text(role.label, style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.onSurface)
            Glyph(Icon.expand, size = 18.dp, tint = MaterialTheme.colorScheme.onSurface)
        }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            for (option in roles) {
                DropdownMenuItem(
                    text = {
                        Column {
                            Text(option.label)
                            Text(
                                option.summary,
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    },
                    trailingIcon = { if (option == role) Glyph(Icon.check, size = 20.dp) },
                    onClick = {
                        open = false
                        if (option != role) change(option)
                    },
                )
            }
            remove?.let {
                HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
                DropdownMenuItem(
                    text = { Text("Remove from space", color = MaterialTheme.colorScheme.error) },
                    onClick = {
                        open = false
                        it()
                    },
                )
            }
        }
    }
}

class JoinModel(private val workspace: Workspace, val text: String) {
    sealed interface State {
        class Asked : State

        data class Opened(
            val token: InviteToken,
            val invite: Live<Invited?>,
            val inside: Pages<Inside>,
            val join: JoinStep,
        ) : State

        data class Failed(val failure: Failure, val again: Boolean) : State

        data object Closed : State
    }

    sealed interface JoinStep {
        data object Idle : JoinStep

        class Asked : JoinStep

        data class Refused(val failure: Failure) : JoinStep
    }

    private val _state = MutableStateFlow<State>(
        if (text.isEmpty()) {
            State.Failed(Failure.Said("This invite link is incomplete."), again = false)
        } else {
            State.Asked()
        },
    )
    val state: StateFlow<State> = _state.asStateFlow()

    init {
        val initial = _state.value
        if (initial is State.Asked) unlock(initial)
    }

    fun open() {
        if (_state.value !is State.Failed) return
        val asked = State.Asked()
        _state.value = asked
        unlock(asked)
    }

    private fun unlock(asked: State.Asked) {
        workspace.scope.launch {
            val next = try {
                val opened = workspace.client.mutation<Opened?>("_embedded/keys:unlock", mapOf("value" to text))
                if (_state.value !== asked) return@launch
                if (opened == null) {
                    State.Failed(Failure.Said("This isn’t a valid invite link."), again = false)
                } else {
                    State.Opened(
                        token = opened.token,
                        invite = workspace.client.live<Invited?>(workspace.scope, "invites:get", mapOf("token" to opened.token.raw)),
                        inside = workspace.client.pages<Inside>(workspace.scope, "invites:members", mapOf("token" to opened.token.raw), 8.0) { it.user.raw },
                        join = JoinStep.Idle,
                    )
                }
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                State.Failed(joinRefusal(error), again = true)
            }
            if (_state.value === asked) _state.value = next
        }
    }

    fun join() {
        val opened = _state.value as? State.Opened ?: return
        if (opened.join is JoinStep.Asked) return
        val asked = JoinStep.Asked()
        _state.value = opened.copy(join = asked)
        workspace.scope.launch {
            val refused = try {
                val space = workspace.client.mutation<SpaceId>("spaces:join", mapOf("token" to opened.token.raw))
                val now = _state.value as? State.Opened
                if (now?.join === asked) {
                    _state.value = now.copy(join = JoinStep.Idle)
                    enter(space)
                }
                return@launch
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                joinRefusal(error)
            }
            val now = _state.value as? State.Opened
            if (now?.join === asked) _state.value = now.copy(join = JoinStep.Refused(refused))
        }
    }

    fun enter(space: SpaceId) {
        if (_state.value !is State.Opened) return
        if (workspace.route.value == Route.Join(this)) workspace.back()
        workspace.go(Route.Space(space))
    }

    fun reopen() {
        val opened = _state.value as? State.Opened ?: return
        opened.invite.reopen()
        opened.inside.reopen()
    }

    fun close() {
        val opened = _state.value as? State.Opened
        _state.value = State.Closed
        opened?.invite?.close()
        opened?.inside?.close()
    }
}

@Composable
fun JoinScreen(workspace: Workspace, join: JoinModel) {
    val state by join.state.collectAsStateWithLifecycle()
    when (val current = state) {
        is JoinModel.State.Asked, JoinModel.State.Closed ->
            Waiting(Modifier.windowInsetsPadding(WindowInsets.safeDrawing))
        is JoinModel.State.Failed -> Column(
            Modifier.fillMaxSize().windowInsetsPadding(WindowInsets.safeDrawing),
            verticalArrangement = Arrangement.Center,
        ) {
            Empty(
                "This invite didn’t open",
                current.failure,
                action = if (current.again) "Try again" to join::open else "Back" to workspace::back,
            )
        }
        is JoinModel.State.Opened -> {
            val invitedState by current.invite.state.collectAsStateWithLifecycle()
            val insideState by current.inside.state.collectAsStateWithLifecycle()
            when (val inv = invitedState) {
                QueryState.Asked -> Waiting(Modifier.windowInsetsPadding(WindowInsets.safeDrawing))
                is QueryState.Failed -> Column(
                    Modifier.fillMaxSize().windowInsetsPadding(WindowInsets.safeDrawing),
                    verticalArrangement = Arrangement.Center,
                ) {
                    Empty("This invite didn’t open", inv.failure, action = "Try again" to join::reopen)
                }
                is QueryState.Ready -> if (inv.value == null) {
                    Column(
                        Modifier.fillMaxSize().windowInsetsPadding(WindowInsets.safeDrawing),
                        verticalArrangement = Arrangement.Center,
                    ) {
                        Empty(
                            "Invite link expired",
                            "Someone else joined with it, or it was revoked.",
                            action = "Back" to workspace::back,
                        )
                    }
                } else {
                    Invitation(workspace, join, current.join, inv.value, insideState)
                }
            }
        }
    }
}

@Composable
private fun Invitation(
    workspace: Workspace,
    join: JoinModel,
    step: JoinModel.JoinStep,
    invited: Invited,
    inside: PagesState<Inside>,
) {
    val named = invited.title?.ifEmpty { null } ?: "Sealed space"
    val verb = if (invited.invite.role.canEdit) "edit" else "view"
    val joining = step is JoinModel.JoinStep.Asked
    val failure = (step as? JoinModel.JoinStep.Refused)?.failure

    Column(
        Modifier
            .fillMaxSize()
            .windowInsetsPadding(WindowInsets.safeDrawing)
            .verticalScroll(rememberScrollState())
            .padding(horizontal = 24.dp),
    ) {
        Spacer(Modifier.weight(1f))
        Column(Modifier.widthIn(max = 480.dp)) {
            Faces(inside.items)
            Spacer(Modifier.height(24.dp))
            Text(named, style = MaterialTheme.typography.headlineMedium, color = MaterialTheme.colorScheme.onSurface)
            Spacer(Modifier.height(8.dp))
            Text(
                if (invited.member) {
                    "You’re already in this space."
                } else {
                    "${invited.invite.name} invited you to $verb.${among(inside.items.map { it.name }, inside.isExhausted)}"
                },
                style = MaterialTheme.typography.bodyLarge,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            failure?.let { ErrorText(it, Modifier.padding(top = 16.dp)) }
            Spacer(Modifier.height(32.dp))
            if (invited.member) {
                Primary("Open", { join.enter(invited.invite.space) }, Modifier.fillMaxWidth())
            } else {
                Primary(
                    if (joining) "Joining…" else "Join",
                    join::join,
                    Modifier.fillMaxWidth(),
                    enabled = !joining,
                )
                Spacer(Modifier.height(12.dp))
                Secondary("Not now", workspace::back, Modifier.fillMaxWidth())
            }
        }
        Spacer(Modifier.weight(1f))
    }
}

@Composable
private fun Faces(people: List<Inside>, size: Dp = 44.dp) {
    if (people.isEmpty()) {
        Box(Modifier.height(size)) {
            CircularProgressIndicator(
                Modifier.size(24.dp),
                strokeWidth = 2.5.dp,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        return
    }
    Row {
        people.forEachIndexed { at, one ->
            PersonMark(
                one.user,
                one.name,
                size,
                Modifier.offset(x = -size / 4 * at).border(2.dp, MaterialTheme.colorScheme.surface, CircleShape),
            )
        }
    }
}

private fun among(names: List<String>, whole: Boolean): String {
    if (names.isEmpty()) return ""
    val said = listed(if (whole) names else names + "others")
    return " $said ${if (names.size == 1 && whole) "is" else "are"} in it."
}

@Composable
fun Together(workspace: Workspace, space: SpaceId) {
    // Offline alone: the unsent count in `sync` rises and falls with every keystroke.
    val offline by remember(workspace) {
        workspace.sync.map { it.isOffline }.distinctUntilChanged()
    }.collectAsStateWithLifecycle(initialValue = workspace.sync.value.isOffline)
    if (!offline) return
    val rooms by remember(workspace) { workspace.client.peersFlow }.collectAsStateWithLifecycle(initialValue = null)
    val room = rooms?.firstOrNull { it.audience == space.raw } ?: return
    val members = remember(space) {
        workspace.client.live<List<MemberRow>>(
            workspace.scope,
            "members:list",
            mapOf("space" to space.raw),
        )
    }
    DisposableEffect(members) { onDispose { members.close() } }
    val membersState by members.state.collectAsStateWithLifecycle()

    val me = (workspace.entry(space)?.member?.user ?: workspace.user).raw
    val names = remember(membersState) { membersState.valueOrNull.orEmpty().associate { it.user.raw to it.name } }
    val others = room.members.filter { it.user != me }
    val direct = others.filter { it.via != null }
    val later = others.filter { it.via == null }
    val mine = room.members.any { it.user == me && it.via != null }
    if (direct.isEmpty() && !mine) return

    val nameOf = { member: PeerMember -> names[member.user] ?: "Someone" }
    val together = (if (mine) listOf("your other device") else emptyList()) + direct.map(nameOf)
    val line = "Offline · editing directly with ${listed(together)}" +
        if (later.isEmpty()) "" else " · ${listed(later.map(nameOf))} on reconnect"

    Row(
        Modifier
            .fillMaxWidth()
            .padding(vertical = 8.dp)
            .background(MaterialTheme.colorScheme.surfaceContainerHigh, RoundedCornerShape(12.dp))
            .padding(horizontal = 14.dp, vertical = 10.dp)
            .semantics { liveRegion = LiveRegionMode.Polite },
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (direct.isNotEmpty()) {
            Row {
                direct.forEachIndexed { at, member ->
                    PersonMark(
                        UserId(member.user),
                        nameOf(member),
                        22.dp,
                        Modifier
                            .offset(x = -6.dp * at)
                            .border(1.5.dp, MaterialTheme.colorScheme.surfaceContainerHigh, CircleShape),
                    )
                }
            }
        }
        Text(
            line,
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurface,
            modifier = Modifier.weight(1f),
        )
    }
}
