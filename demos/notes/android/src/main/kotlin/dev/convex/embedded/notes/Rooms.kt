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
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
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
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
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
import dev.convex.android.EmbeddedErrorCode
import dev.convex.android.PeerMember
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch

private val ROLES = listOf(
    "owner" to "Writes pages and manages members",
    "editor" to "Writes pages",
    "viewer" to "Reads pages",
)

/** The roles a link can give: anyone but an owner. */
private val LINKED = ROLES.filter { it.first != "owner" }

private fun title(role: String): String = role.replaceFirstChar { it.uppercase() }

/** The address an invite link names, as the share sheet shows it under the role. */
private val LINK = BuildConfig.LINK_ORIGIN.substringAfter("://")

/** A refusal of an invite link as the person reads it (`demos/notes/web/src/share.tsx`). */
private fun shareRefusal(error: Throwable): Failure =
    when (codeOf(error)) {
        EmbeddedErrorCode.UNHELD, EmbeddedErrorCode.OFFLINE -> Failure.Said("You’re offline. Share a link once you’re back online.")
        EmbeddedErrorCode.INVALID_ARGUMENT -> Failure.Said("This space has no keys of its own yet, so it can’t take an invite link. Spaces you make with New space can.")
        else -> explain(error)
    }

/** A refusal of a join as the person reads it (`demos/notes/web/src/join.tsx`). */
private fun joinRefusal(error: Throwable): Failure =
    when {
        codeOf(error) == EmbeddedErrorCode.UNHELD || codeOf(error) == EmbeddedErrorCode.OFFLINE -> Failure.Said("You’re offline. Join once you’re back online.")
        codeOf(error) == EmbeddedErrorCode.INVALID_ARGUMENT || appCode(error) == "NOT_FOUND" ->
            Failure.Said("Someone else joined with this link, or it was turned off. Ask for a new one.")
        else -> explain(error)
    }

/** The invite section's last mint: none, one asked and not yet answered, its link shown as a code to scan, or a refusal. */
private sealed interface Minted {
    data object None : Minted

    data object Asked : Minted

    data class Shown(val link: String, val role: String) : Minted

    data class Failed(val failure: Failure) : Minted
}

/**
 * Sharing a space, as Material's full-screen dialog for a task with a list: each member under
 * their mark with their role, which an owner changes or removes, then an owner's invite link. A
 * link goes out through the platform's share sheet, its text in the fragment no server receives,
 * and whoever opens it first joins in the role it names (docs/spec/sync/keys.yaml, Invited), and
 * is then shown as a code to scan, the link `keys.invite` answers. In a private space each
 * member's code is also checked in person (Trusted).
 */
@Composable
fun ShareDialog(workspace: Workspace, space: String, close: () -> Unit) {
    val scope = rememberCoroutineScope()
    val entry = workspace.entry(space)
    val owner = entry?.member?.role == "owner"
    val private = entry?.space?.private == true
    val members = remember(space) { workspace.client.pages<MemberRow>(workspace.scope, "members:list", mapOf("space" to space), 64.0) { it.id }.whole() }
    DisposableEffect(members) { onDispose { members.close() } }
    val links = remember(space, owner) {
        if (owner) workspace.client.pages<InviteRow>(workspace.scope, "invites:list", mapOf("space" to space), 16.0) { it.id } else null
    }
    DisposableEffect(links) { onDispose { links?.close() } }
    var verifying by remember { mutableStateOf(false) }
    var role by remember { mutableStateOf("editor") }
    var minted by remember { mutableStateOf<Minted>(Minted.None) }
    val unverified = workspace.keys.value?.unverified?.toSet() ?: emptySet()
    val colors = ListItemDefaults.colors(containerColor = MaterialTheme.colorScheme.surface)
    val report = { error: Throwable -> minted = Minted.Failed(explain(error)) }
    val share = {
        val joins = role
        minted = Minted.Asked
        scope.launch {
            minted = try {
                Minted.Shown(workspace.invite(space, joins), joins)
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                Minted.Failed(shareRefusal(error))
            }
        }
        Unit
    }
    Dialog(onDismissRequest = close, properties = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false)) {
        Surface(color = MaterialTheme.colorScheme.surface, modifier = Modifier.fillMaxSize()) {
            if (verifying) {
                Verify(workspace) { verifying = false }
                return@Surface
            }
            Column(Modifier.fillMaxSize()) {
                Bar(navigation = { Close(close) }, title = entry?.let(workspace::name)?.ifEmpty { null } ?: "Share this space")
                LazyColumn(Modifier.weight(1f).windowInsetsPadding(WindowInsets.navigationBars), contentPadding = PaddingValues(bottom = 24.dp)) {
                    item(key = "members") { Subheader("Members") }
                    if (members.status == Pages.Status.LoadingFirstPage) item(key = "loading") { Box(Modifier.fillMaxWidth().height(96.dp)) { Waiting() } }
                    items(members.results, key = { it.id }) { member ->
                        val you = member.user == workspace.user
                        ListItem(
                            content = { Text(if (you) "You" else member.name, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                            supportingContent = {
                                Text(
                                    if (private && !you && member.user in unverified) "Their key changed. Check codes again before sharing more." else title(member.role),
                                    color = if (private && !you && member.user in unverified) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            },
                            leadingContent = { PersonMark(member.user, member.name, 40.dp) },
                            trailingContent = if (owner && !you) {
                                {
                                    RoleMenu(member.role, ROLES, remove = { scope.launch { workspace.run("members:remove", mapOf("id" to member.id)) } }) { next ->
                                        scope.launch { workspace.run("members:update", mapOf("id" to member.id, "role" to next)) }
                                    }
                                }
                            } else {
                                null
                            },
                            colors = colors,
                        )
                    }
                    item(key = "foot") {
                        Text(
                            "Editors write pages. Viewers read them." +
                                if (private) " This space is sealed: its pages open only on members’ own devices." else "",
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.padding(horizontal = 16.dp, vertical = 12.dp),
                        )
                        if (private) TextButton(onClick = { verifying = true }, modifier = Modifier.padding(horizontal = 4.dp)) { Text("Check codes in person") }
                    }
                    if (links != null) {
                        item(key = "invite") {
                            Subheader("Invite with a link")
                            ListItem(
                                content = { Text("Whoever opens the link joins as") },
                                supportingContent = if (LINK.isEmpty()) null else ({ Text("$LINK/join", maxLines = 1, overflow = TextOverflow.Ellipsis) }),
                                trailingContent = { RoleMenu(role, LINKED) { role = it } },
                                colors = colors,
                            )
                            Column(Modifier.padding(horizontal = 16.dp).padding(top = 8.dp)) {
                                Primary("Share link", share, Modifier.fillMaxWidth(), enabled = minted != Minted.Asked && LINK.isNotEmpty())
                                (minted as? Minted.Failed)?.let { ErrorText(it.failure, Modifier.padding(top = 12.dp)) }
                                Text(
                                    if (LINK.isEmpty()) {
                                        "This build has no web address to put in a link. Build it with the deployment it syncs with."
                                    } else {
                                        "Share link opens Nearby Share and your messaging apps. Each link adds one person. Turn a link off to stop anyone joining with it."
                                    },
                                    style = MaterialTheme.typography.bodyMedium,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    modifier = Modifier.padding(top = 16.dp),
                                )
                            }
                        }
                        (minted as? Minted.Shown)?.let { shown ->
                            item(key = "scan") {
                                Subheader("Scan to join")
                                Box(Modifier.fillMaxWidth().padding(vertical = 8.dp), contentAlignment = Alignment.Center) { Qr(shown.link, size = 220.dp) }
                                Text(
                                    "Someone beside you can scan this with their camera to join as ${title(shown.role)}. It’s the link you just shared, so it adds one person too.",
                                    style = MaterialTheme.typography.bodyMedium,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    modifier = Modifier.padding(horizontal = 16.dp, vertical = 12.dp),
                                )
                            }
                        }
                        if (links.results.isNotEmpty()) item(key = "open") { Subheader("Open links") }
                        items(links.results, key = { it.id }) { link ->
                            ListItem(
                                content = { Text("Joins as ${title(link.role)}") },
                                supportingContent = { Text("Made ${relative(link.created)}") },
                                trailingContent = {
                                    TextButton(onClick = {
                                        scope.launch {
                                            try {
                                                workspace.client.mutation("invites:remove", mapOf("id" to link.id))
                                            } catch (error: CancellationException) {
                                                throw error
                                            } catch (error: Exception) {
                                                report(error)
                                            }
                                        }
                                    }) { Text("Turn off") }
                                },
                                colors = colors,
                            )
                        }
                    }
                }
            }
        }
    }
}

/** A role as Material's outlined menu button, its menu each of [roles] with what it can do, and Remove. */
@Composable
private fun RoleMenu(role: String, roles: List<Pair<String, String>>, remove: (() -> Unit)? = null, change: (String) -> Unit) {
    var open by remember { mutableStateOf(false) }
    Box(Modifier.padding(end = 4.dp)) {
        OutlinedButton(onClick = { open = true }, contentPadding = PaddingValues(start = 12.dp, end = 8.dp), modifier = Modifier.height(32.dp)) {
            Text(title(role), style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.onSurface)
            Glyph(Icon.expand, size = 18.dp, tint = MaterialTheme.colorScheme.onSurface)
        }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            for ((value, line) in roles) {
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
 * An invite link opened (docs/spec/sync/keys.yaml, Invited): `keys.unlock` of its text files the
 * join and answers the invite's token, by which the app's `invites` row is read, then Join runs
 * `spaces.join`, whose membership row admits this person. The link opens here directly, so the
 * unlock runs as the screen first shows, once however often it is shown.
 */
class JoinModel(private val workspace: Workspace, val text: String) {
    /**
     * Where the invite stands. [Asked] waits on the unlock it names and ends on that answer only
     * while still the current state; [Closed] is the screen gone, which no later answer leaves.
     */
    sealed interface State {
        class Asked : State

        data class Opened(val token: String, val invite: Live<Invited?>, val inside: Pages<Inside>, val join: Join) : State

        data class Failed(val failure: Failure, val again: Boolean) : State

        data object Closed : State
    }

    /** Join on an opened invite: [Asked] waits on `spaces:join` and the spaces list holding the space. */
    sealed interface Join {
        data object Idle : Join

        class Asked : Join

        data class Refused(val failure: Failure) : Join
    }

    var state: State by mutableStateOf(if (text.isEmpty()) State.Failed(Failure.Said("This link is missing its last part. Open the whole link you were sent."), again = false) else State.Asked())
        private set
    val joining: Boolean
        get() = (state as? State.Opened)?.join is Join.Asked
    val failure: Failure?
        get() = ((state as? State.Opened)?.join as? Join.Refused)?.failure

    init {
        (state as? State.Asked)?.let(::unlock)
    }

    /** Files the join: as the screen first shows, and again after it failed. */
    fun open() {
        if (state !is State.Failed) return
        val asked = State.Asked()
        state = asked
        unlock(asked)
    }

    private fun unlock(asked: State.Asked) {
        workspace.scope.launch {
            val next = try {
                val opened = workspace.client.mutation<Opened?>("_embedded/keys:unlock", mapOf("value" to text))
                if (state !== asked) return@launch
                if (opened == null) {
                    State.Failed(Failure.Said("This isn’t an invite link. Open the whole link you were sent."), again = false)
                } else {
                    State.Opened(
                        opened.token,
                        workspace.client.live<Invited?>(workspace.scope, "invites:get", mapOf("token" to opened.token)),
                        workspace.client.pages<Inside>(workspace.scope, "invites:members", mapOf("token" to opened.token), 8.0) { it.user },
                        Join.Idle,
                    )
                }
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                State.Failed(joinRefusal(error), again = true)
            }
            if (state === asked) state = next
        }
    }

    /**
     * Joins the space, then opens its home page once the spaces list holds it, so the page opens
     * knowing whether the space is private. Nothing opens once the screen has closed.
     */
    fun join() {
        val opened = state as? State.Opened ?: return
        if (opened.join is Join.Asked) return
        val asked = Join.Asked()
        state = opened.copy(join = asked)
        workspace.scope.launch {
            val refused = try {
                val space = workspace.client.mutation<String>("spaces:join", mapOf("token" to opened.token))
                snapshotFlow { workspace.entry(space) != null || workspace.spaces.failure != null || (state as? State.Opened)?.join !== asked }.first { it }
                val now = state as? State.Opened
                if (now?.join === asked) {
                    state = now.copy(join = Join.Idle)
                    enter(space, now.invite.value?.home)
                }
                return@launch
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                joinRefusal(error)
            }
            val now = state as? State.Opened
            if (now?.join === asked) state = now.copy(join = Join.Refused(refused))
        }
    }

    /** Leaves this screen for [space]'s [home] page, or the space when it has none. */
    fun enter(space: String, home: String?) {
        if (state !is State.Opened) return
        if (workspace.route == Route.Join(text)) workspace.back()
        workspace.go(if (home == null) Route.Space(space) else Route.Page(home, space))
    }

    fun reopen() {
        val opened = state as? State.Opened ?: return
        opened.invite.reopen()
        opened.inside.reopen()
    }

    /** The screen is gone: a join or unlock still running ends without a word. A second close does nothing more. */
    fun close() {
        val opened = state as? State.Opened
        state = State.Closed
        opened?.invite?.close()
        opened?.inside?.close()
    }
}

/** The screen an invite link opens: who invited, who is in the space, and Join or Not now. */
@Composable
fun JoinScreen(workspace: Workspace, text: String) {
    val join = remember(text) { workspace.joining(text) }
    when (val state = join.state) {
        is JoinModel.State.Asked, JoinModel.State.Closed -> Waiting(Modifier.windowInsetsPadding(WindowInsets.safeDrawing))
        is JoinModel.State.Failed -> Column(Modifier.fillMaxSize().windowInsetsPadding(WindowInsets.safeDrawing), verticalArrangement = Arrangement.Center) {
            Empty(
                "This invite didn’t open",
                state.failure,
                action = if (state.again) "Try again" to join::open else "Go to Home" to workspace::back,
            )
        }
        is JoinModel.State.Opened -> {
            val invited = state.invite.state
            when {
                invited is Live.State.Unloaded -> Waiting(Modifier.windowInsetsPadding(WindowInsets.safeDrawing))
                invited is Live.State.Failed -> Column(Modifier.fillMaxSize().windowInsetsPadding(WindowInsets.safeDrawing), verticalArrangement = Arrangement.Center) {
                    Empty("This invite didn’t open", invited.failure, action = "Try again" to join::reopen)
                }
                invited is Live.State.Ready && invited.value == null -> Column(Modifier.fillMaxSize().windowInsetsPadding(WindowInsets.safeDrawing), verticalArrangement = Arrangement.Center) {
                    Empty(
                        "This link doesn’t work anymore",
                        "Someone else joined with it, or it was turned off. Ask for a new one.",
                        action = "Go to Home" to workspace::back,
                    )
                }
                invited is Live.State.Ready -> invited.value?.let { Invitation(workspace, join, it, state.inside) }
            }
        }
    }
}

@Composable
private fun Invitation(workspace: Workspace, join: JoinModel, invited: Invited, inside: Pages<Inside>) {
    val named = invited.title?.ifEmpty { null } ?: "A sealed space"
    val verb = if (invited.invite.role == "editor") "edit" else "read"
    Column(
        Modifier.fillMaxSize().windowInsetsPadding(WindowInsets.safeDrawing).verticalScroll(rememberScrollState()).padding(horizontal = 24.dp),
    ) {
        Spacer(Modifier.weight(1f))
        Column(Modifier.widthIn(max = 480.dp)) {
            Faces(inside.results)
            Spacer(Modifier.height(24.dp))
            Text(named, style = MaterialTheme.typography.headlineMedium, color = MaterialTheme.colorScheme.onSurface)
            Spacer(Modifier.height(8.dp))
            Text(
                if (invited.member) "You’re already in this space." else "${invited.invite.name} invited you to $verb.${among(inside.results.map { it.name }, inside.status == Pages.Status.Exhausted)}",
                style = MaterialTheme.typography.bodyLarge,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            join.failure?.let { ErrorText(it, Modifier.padding(top = 16.dp)) }
            Spacer(Modifier.height(36.dp))
            if (invited.member) {
                Primary("Open", { join.enter(invited.invite.space, invited.home) }, Modifier.fillMaxWidth())
            } else {
                Primary(if (join.joining) "Joining" else "Join", join::join, Modifier.fillMaxWidth(), enabled = !join.joining)
                Spacer(Modifier.height(12.dp))
                Secondary("Not now", workspace::back, Modifier.fillMaxWidth())
            }
        }
        Spacer(Modifier.weight(1f))
        Text(
            "Once you’ve joined, you and the others edit together directly, even with no internet when you’re in the same place.",
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(vertical = 24.dp),
        )
    }
}

/** The marks of the people in a space, each overlapping the one before, ringed in the page's paper. */
@Composable
private fun Faces(people: List<Inside>, size: Dp = 44.dp) {
    if (people.isEmpty()) {
        Box(Modifier.height(size)) { CircularProgressIndicator(Modifier.size(24.dp), strokeWidth = 2.5.dp, color = MaterialTheme.colorScheme.onSurfaceVariant) }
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

/** " Robel and Alex are in it.", from the names loaded so far; "and others" while more remain. */
private fun among(names: List<String>, whole: Boolean): String {
    if (names.isEmpty()) return ""
    val said = listed(if (whole) names else names + "others")
    return " $said ${if (names.size == 1 && whole) "is" else "are"} in it."
}

/**
 * A page's line while the deployment is out of reach and this phone is linked directly to some of
 * the space's members (`peersFlow`, docs/spec/sync/peers.yaml, Observed): who edits together now,
 * and who gets it once this phone is back online. A member is named by the user id the space's
 * verified keyring log names, with their mark; the name is the app's own `members` row for that
 * user. The rooms are reported only while the line is collecting them, so only while offline.
 */
@Composable
fun Together(workspace: Workspace, space: String) {
    if (workspace.app.connection.link != Connection.Link.Offline) return
    val rooms by remember(workspace) { workspace.client.peersFlow }.collectAsState(initial = null)
    val room = rooms?.firstOrNull { it.audience == space } ?: return
    val members = remember(space) { workspace.client.pages<MemberRow>(workspace.scope, "members:list", mapOf("space" to space), 64.0) { it.id }.whole() }
    DisposableEffect(members) { onDispose { members.close() } }
    val me = workspace.entry(space)?.member?.user ?: workspace.user
    val names = members.results.associate { it.user to it.name }
    val others = room.members.filter { it.user != me }
    val direct = others.filter { it.via != null }
    val later = others.filter { it.via == null }
    val mine = room.members.any { it.user == me && it.via != null }
    if (direct.isEmpty() && !mine) return
    val name = { member: PeerMember -> names[member.user] ?: "Someone" }
    val together = (if (mine) listOf("your other device") else emptyList()) + direct.map(name)
    val line = "Offline. You and ${listed(together)} are editing directly" +
        if (later.isEmpty()) "." else "; ${listed(later.map(name))} ${if (later.size == 1) "gets" else "get"} it when you’re back online."
    Row(
        Modifier.fillMaxWidth().padding(top = 12.dp)
            .background(MaterialTheme.colorScheme.surfaceContainerHighest, RoundedCornerShape(16.dp))
            .padding(horizontal = 16.dp, vertical = 12.dp)
            .semantics { liveRegion = LiveRegionMode.Polite },
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (direct.isNotEmpty()) {
            Row {
                direct.forEachIndexed { at, member ->
                    PersonMark(member.user, name(member), 24.dp, Modifier.offset(x = -6.dp * at).border(1.5.dp, MaterialTheme.colorScheme.surfaceContainerHighest, CircleShape))
                }
            }
        }
        Text(line, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurface, modifier = Modifier.weight(1f))
    }
}
