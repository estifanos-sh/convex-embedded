package dev.convex.embedded.notes

import android.content.Context
import android.os.SystemClock
import android.util.Log
import android.view.Choreographer
import androidx.compose.foundation.text.input.placeCursorAtEnd
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.text.TextRange
import dev.convex.android.SessionState
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.stateIn
import kotlinx.serialization.json.JsonElement
import kotlin.coroutines.resume
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.mapNotNull
import kotlinx.coroutines.launch
import kotlinx.coroutines.suspendCancellableCoroutine

/**
 * What a launch extra asks the app to do by itself, through the same models a person's taps
 * drive, so an emulator run shows and measures the app with no hand on it and no UI reaching it
 * (`adb shell am start -n dev.convex.embedded.notes/.NotesActivity -e drill <steps>`). Steps are
 * separated by `;`:
 *
 * - `signin:<name>` signs in or up as `name` with a passkey; the system's passkey sheet waits for
 *   its tap, which the drill's runner gives (`bench/p2p.ts`);
 * - `seed` writes this device's part of the screenshot workspace once `convex run seed:run` wrote
 *   the rest: a private space, sealed here, and the favorites;
 * - `open:<title>` opens the page of that title; `home` closes every screen;
 * - `slash`, `format`, `share`, `history`, `comments` show those on the open page; `trash`,
 *   `settings`, `locked` and `search:<words>` those screens;
 * - `theme:dark|light|system` pins the theme for a screenshot; `state` logs what the reads hold;
 * - `type` types a sentence at the end of the open page, a keystroke at a time, and logs its span;
 * - `write:<title>|<text>` makes a page of that title in the first shared space, writes `text` into
 *   its one block a keystroke at a time, and opens it;
 * - `focus` puts the cursor at the end of the open page's last block of text, so keys an
 *   `adb shell input text` sends land there;
 * - `title` puts the cursor at the end of the open page's title, the first line of its one field
 *   with the page's first paragraph, so keys an `adb shell input` sends land there; `title:<text>`
 *   then presses Enter there and types `text`, a key a frame, as the field's input hands each over;
 * - `dump` logs each shared space's pages, each as its title and its blocks' text in order;
 * - `peers` logs the session's links and each room member's turns and the user carrying them;
 * - `keys` logs this device's keys as the core reports them: its state and each keyring it holds;
 * - `request` logs the text a locked device asks one of its account's devices to scan;
 *   `unlock:<text>` gives a text to `keys.unlock`, as a scan of it does;
 * - `newspace:<title>` makes a shared space of that title on this device and opens it;
 * - `made:<kind>|<name>` makes a space of that kind and name; `page:<space>|<title>|<text>` a page in
 *   the space of that name, its one block `text`;
 * - `unlocked` waits for this device's keys unlocked, `idle` for the socket open and no write
 *   unsettled, `offline` for the socket lost, `linked` for a link to another device;
 * - `exchange:<mine>|<theirs>|<n>|<ms>` appends `n` letters to the first block of `mine` while it
 *   watches `theirs`', as the Swift app's does, then logs `drill shows <n>` on each change of it;
 *   `open` holds the page's reads, so both answer from the store while the deployment is cut.
 *
 * The activity is `singleTop`, so a drill sent to a running app arrives in `onNewIntent`.
 */
object Drill {
    suspend fun run(app: AppModel, activity: Context, steps: String) {
        for (step in steps.split(';').map { it.trim() }.filter { it.isNotEmpty() }) {
            try {
                step(app, activity, step)
                Log.i(TAG, "drill $step done")
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                Log.i(TAG, "drill $step failed: ${describe(error)}")
            }
        }
    }

    private suspend fun step(app: AppModel, activity: Context, step: String) {
        val (verb, rest) = step.split(':', limit = 2).let { it[0] to it.getOrNull(1).orEmpty() }
        if (verb == "signin") {
            app.signIn(rest, activity)
            (app.auth as? AppModel.Auth.Failed)?.let { Log.i(TAG, "drill signin ${it.message}") }
            return
        }
        if (verb == "theme") {
            app.dark = when (rest) {
                "dark" -> true
                "light" -> false
                else -> null
            }
            return
        }
        until { app.workspace != null }
        val workspace = app.workspace ?: return
        if (verb == "state") {
            Log.i(
                TAG,
                "drill state link ${app.connection.link} spaces ${workspace.spaces.status} ${workspace.spaces.failure} " +
                    "pins ${workspace.pins.status} ${workspace.pins.failure} recent ${workspace.recent.status} " +
                    "keys ${workspace.keys.state::class.simpleName} ${workspace.keys.failure} devices ${workspace.devices.failure}",
            )
            return
        }
        when (verb) {
            "seed" -> seed(workspace)
            "home" -> while (workspace.stack.isNotEmpty()) workspace.back()
            "open" -> open(workspace, rest)
            "slash" -> page(workspace)?.let { page ->
                val block = page.body.entries.firstNotNullOfOrNull { entry -> page.body.block(entry.id)?.takeIf { it.text && it.type == "paragraph" } } ?: return
                page.body.focus = Body.Focus(block.id, TextRange(block.field.text.length))
                until { page.body.focused == block.id }
                page.body.slash = Body.Slash(block.id, block.field.text.length, "")
            }
            "format" -> page(workspace)?.let { page ->
                val block = page.body.entries.firstNotNullOfOrNull { entry -> page.body.block(entry.id)?.takeIf { it.text && it.field.text.length > 12 } } ?: return
                page.body.focus = Body.Focus(block.id, TextRange(0, 9))
            }
            "share" -> page(workspace)?.sharing = true
            "history" -> page(workspace)?.let { page ->
                workspace.go(Route.History(page.id, page.space))
                until { page.revisions.value != null }
                page.preview = page.revisions.value?.page?.filter { it.status == "retained" }?.maxByOrNull { if (it.origin == "rejected") Double.MAX_VALUE else it.createdAt }
            }
            "comments" -> page(workspace)?.openComments()
            "search" -> {
                until { workspace.spaces.status != Pages.Status.LoadingFirstPage }
                workspace.go(Route.Search)
                workspace.search?.type(rest)
            }
            "trash" -> workspace.go(Route.Trash, replace = true)
            "devices" -> workspace.go(Route.Devices, replace = true)
            "space" -> {
                until { workspace.spaces.status != Pages.Status.LoadingFirstPage }
                workspace.spaces.results.firstOrNull { workspace.name(it) == rest }?.let { workspace.go(Route.Space(it.space.id)) }
            }
            "approve" -> workspace.approving = rest
            "add" -> workspace.adding = true
            "members" -> (workspace.route as? Route.Space)?.let { workspace.sharing = it.id }
            "locked" -> workspace.go(Route.Locked, replace = true)
            "type" -> type(workspace)
            "write" -> write(workspace, rest)
            "focus" -> page(workspace)?.let { page ->
                until { page.loaded }
                val body = page.body
                val block = body.entries.asReversed().firstNotNullOfOrNull { entry -> body.block(entry.id)?.takeIf { it.text } } ?: return
                body.focus = Body.Focus(block.id, TextRange(block.field.text.length))
                until { body.focused == block.id }
            }
            "title" -> page(workspace)?.let { page ->
                until { page.loaded }
                title(page, rest)
            }
            "dump" -> dump(workspace)
            "request" -> {
                until { workspace.keys.value?.let { it.request != null || it.kind == "unlocked" } == true }
                Log.i(TAG, "drill request ${workspace.keys.value?.request ?: "none"}")
            }
            "unlock" -> Log.i(TAG, "drill unlock ${workspace.unlock(rest)}")
            "peers" -> {
                val rooms = workspace.client.peersFlow.first().joinToString(" | ") { room ->
                    "${room.audience}: " + room.members.joinToString(", ") { "${it.user} ${it.held}/${it.heard} via ${it.via ?: "none"}" }
                }
                Log.i(TAG, "drill peers session ${app.session} rooms $rooms")
            }
            "keys" -> {
                val report = workspace.client.keysFlow.first()
                val rings = report.keyrings.joinToString(" | ") {
                    "${it.table ?: "account"} ${it.principal} length ${it.length} generations ${it.generations} members ${it.members} split ${it.split}"
                }
                Log.i(TAG, "drill keys ${report.state} devices ${report.devices.size} waiting ${report.waiting} withheld ${report.withheld} pending ${report.pending} forged ${report.forged} rings $rings")
            }
            "made" -> made(workspace, rest)
            "page" -> page(workspace, rest)
            "unlocked" -> until { workspace.keys.value?.kind == "unlocked" }
            "idle" -> until { app.connection.link == Connection.Link.Online && app.connection.unsent == 0 }
            "offline" -> until { app.connection.link == Connection.Link.Offline }
            "linked" -> {
                until { ((app.session as? SessionState.Open)?.links ?: 0) >= 1 }
                // docs/spec/sync/peers.yaml, Keyrings
                workspace.client.peersFlow.first { it.isNotEmpty() }
            }
            // docs/spec/sync/peers.yaml, Scope, Homes
            "roomed" -> {
                until { app.session is SessionState.Open }
                workspace.client.peersFlow.first { rooms -> rooms.any { it.members.isNotEmpty() } }
            }
            "exchange" -> exchange(workspace, rest)
            "newspace" -> {
                workspace.createSpace(private = false, title = rest)
                until { workspace.spaces.results.any { workspace.name(it) == rest } || workspace.spaces.failure != null }
                workspace.spaces.results.firstOrNull { workspace.name(it) == rest }?.let { workspace.go(Route.Space(it.space.id), replace = true) }
            }
        }
    }

    private fun page(workspace: Workspace): PageModel? =
        when (val route = workspace.route) {
            is Route.Page -> workspace.page(route.id, route.space)
            is Route.History -> workspace.page(route.id, route.space)
            else -> null
        }

    /** Opens the first page titled [title] across the spaces, once one of them holds it. */
    private suspend fun open(workspace: Workspace, title: String) {
        val (space, id) = titled(workspace, title)
        hold<JsonElement>(workspace, "pages:get", mapOf("id" to id))
        hold<List<OrderRow>>(workspace, "pages:outline", mapOf("id" to id))
        hold<PageResult<BlockRow>>(workspace, "pages:blocks", mapOf("id" to id, "paginationOpts" to HELD))
        workspace.go(Route.Page(id, space), replace = true)
        val page = snapshotFlow { workspace.page(id, space) }.filterNotNull().first()
        until { page.loaded || page.sealed || page.forged || page.unavailable != null }
    }

    /** The space and id of the first page titled [title] in the spaces the workspace holds, once one holds it. */
    private suspend fun titled(workspace: Workspace, title: String): Pair<String, String> {
        until { workspace.spaces.results.isNotEmpty() }
        val spaces = workspace.spaces.results.map { it.space.id to workspace.space(it.space.id) }
        return snapshotFlow {
            spaces.firstNotNullOfOrNull { (id, space) ->
                space.pages.results.firstOrNull { it.name == title && it.trashedAt == null }?.let { id to it.id }
            }
        }.filterNotNull().first()
    }

    /** The first block of the page [id], once it holds one, as its held read answers it. */
    private suspend fun first(workspace: Workspace, id: String): BlockRow =
        hold<PageResult<BlockRow>>(workspace, "pages:blocks", mapOf("id" to id, "paginationOpts" to HELD))
            .mapNotNull { it.page.firstOrNull() }
            .first()

    /**
     * [name] with [args] subscribed for the app's life, as the page's editor holds its reads, so it
     * answers from the store once the deployment is cut: a read first opened while cut loads until
     * the deployment returns (`docs/spec/principles.yaml`, Deterministic).
     */
    private inline fun <reified T> hold(workspace: Workspace, name: String, args: Map<String, Any?>): Flow<T> =
        held.getOrPut("$name $args") { workspace.client.subscribe<T>(name, args).stateIn(workspace.scope, SharingStarted.Eagerly, null) }
            .mapNotNull { it?.getOrNull() as? T }

    private fun letters(row: BlockRow): Int = row.content.text.count { it in 'a'..'z' }

    /** A space of [kind] (`shared` or `private`) named [name]. */
    private suspend fun made(workspace: Workspace, spec: String) {
        val (kind, name) = spec.split('|', limit = 2).takeIf { it.size == 2 }?.let { it[0] to it[1] } ?: return
        until { workspace.spaces.status != Pages.Status.LoadingFirstPage }
        workspace.createSpace(private = kind == "private", title = name)
        until { workspace.spaces.results.any { workspace.name(it) == name } || workspace.spaces.failure != null }
    }

    /** A page titled [spec]'s second part in the space its first part names, its one block the third, its reads held for the app's life as an open page's are. */
    private suspend fun page(workspace: Workspace, spec: String) {
        val parts = spec.split('|', limit = 3).takeIf { it.size == 3 } ?: return
        until { workspace.spaces.results.any { workspace.name(it) == parts[0] } }
        val space = workspace.spaces.results.firstOrNull { workspace.name(it) == parts[0] }?.space?.id ?: return
        val client = workspace.client
        val page = client.mutation<String>("pages:create", mapOf("space" to space, "parent" to null, "after" to null, "title" to parts[1]))
        client.mutation<String>(
            "blocks:insert",
            mapOf(
                "space" to space, "page" to page, "parent" to null, "after" to null, "type" to "paragraph",
                "props" to Body.defaults("paragraph"), "text" to parts[2],
            ),
        )
        // docs/spec/sync/pages.yaml, Release
        hold<JsonElement>(workspace, "pages:get", mapOf("id" to page))
        hold<List<OrderRow>>(workspace, "pages:outline", mapOf("id" to page))
        hold<PageResult<BlockRow>>(workspace, "pages:blocks", mapOf("id" to page, "paginationOpts" to HELD))
    }

    /**
     * Appends `n` letters to the first block of the page titled `mine`, one every `ms`, each logged
     * `drill wrote <i>` once it landed here, while the first block of `theirs` is watched and its
     * count of letters logged `drill saw <n>` each time it grows; returns once that count is `n`.
     */
    private suspend fun exchange(workspace: Workspace, spec: String) = coroutineScope {
        val parts = spec.split('|').takeIf { it.size == 4 } ?: return@coroutineScope
        val count = parts[2].toInt()
        val gap = parts[3].toLong()
        val client = workspace.client
        val own = titled(workspace, parts[0]).second
        val other = titled(workspace, parts[1]).second
        val block = first(workspace, own)
        first(workspace, other)
        val seen = CompletableDeferred<Unit>()
        workspace.scope.launch {
            var shown = -1
            hold<PageResult<BlockRow>>(workspace, "pages:blocks", mapOf("id" to other, "paginationOpts" to HELD))
                .mapNotNull { blocks -> blocks.page.firstOrNull()?.let(::letters) }
                .collect { letters ->
                    if (seen.isCompleted) {
                        if (letters != shown) Log.i(TAG, "drill shows $letters")
                        shown = letters
                    } else if (letters > shown) {
                        shown = letters
                        Log.i(TAG, "drill saw $letters")
                        if (letters >= count) seen.complete(Unit)
                    }
                }
        }
        // Where a write stands on this device when it shows late: how far each room member's turns
        // reached the store, beside what the watch above shows (docs/spec/sync/peers.yaml, Observed).
        val rooms = workspace.scope.launch {
            workspace.client.peersFlow
                .map { report -> report.flatMap { room -> room.members.map { "${it.held}/${it.heard}" } }.joinToString(" ") }
                .distinctUntilChanged()
                .collect { line ->
                    // docs/spec/queries/watches.yaml, Transition
                    val args = mapOf("id" to other, "paginationOpts" to HELD)
                    val watch = (held["pages:blocks $args"]?.value?.getOrNull() as? PageResult<*>)?.page?.firstOrNull() as? BlockRow
                    Log.i(TAG, "drill held $line watch ${watch?.let(::letters) ?: "none"}")
                    workspace.scope.launch {
                        val fresh = workspace.client.subscribe<PageResult<BlockRow>>("pages:blocks", args).first().getOrNull()
                        Log.i(TAG, "drill store ${fresh?.page?.firstOrNull()?.let(::letters) ?: "none"} at $line")
                    }
                }
        }
        var text = block.content.text
        for (at in 0 until count) {
            val next = text + LETTERS[at % LETTERS.length]
            client.mutation<Unit?>("blocks:type", mapOf("id" to block.id, "text" to next, "base" to text))
            text = next
            Log.i(TAG, "drill wrote ${at + 1}")
            if (at + 1 < count) delay(gap)
        }
        seen.await()
        rooms.cancel()
    }

    /**
     * The device's part of the screenshot workspace, after `convex run seed:run` wrote the shared
     * spaces (`demos/notes/convex/samples.ts`): a private "Journal" whose title, page and block this
     * device seals, which the deployment cannot, and this device's favorites.
     */
    private suspend fun seed(workspace: Workspace) {
        until { workspace.spaces.status != Pages.Status.LoadingFirstPage }
        if (workspace.spaces.results.any { it.space.private }) return
        val client = workspace.client
        val journal = client.mutation<String>("spaces:create", mapOf("kind" to "private", "name" to ""))
        client.mutation<Unit?>("spaces:seal", mapOf("space" to journal, "sealed" to "Journal"))
        val entry = client.mutation<String>(
            "pages:create",
            mapOf("space" to journal, "parent" to null, "after" to null, "title" to "", "sealed" to "Morning pages", "icon" to "🌱"),
        )
        client.mutation<String>(
            "blocks:insert",
            mapOf(
                "space" to journal, "page" to entry, "parent" to null, "after" to null, "type" to "paragraph",
                "props" to emptyMap<String, Any?>(), "text" to "",
                "sealed" to mapOf(
                    "content" to mapOf("text" to "Only my devices can read this.", "marks" to emptyList<Any?>()),
                    "props" to Body.defaults("paragraph"),
                ),
            ),
        )
        for (title in listOf("Launch plan", "Roadmap")) {
            for (each in workspace.spaces.results) {
                val space = workspace.space(each.space.id)
                until { space.pages.status == Pages.Status.Exhausted || space.pages.failure != null }
                space.pages.results.firstOrNull { it.name == title }?.let { client.mutation<Boolean>("local/pins:toggle", mapOf("page" to it.id)) }
            }
        }
    }

    /** Types a sentence at the end of the open page's last block of text, a keystroke at a time, each written before the next. */
    private suspend fun type(workspace: Workspace) {
        val page = page(workspace) ?: return refused("no page is shown")
        until { page.loaded || page.unavailable != null }
        page.unavailable?.let { return refused("the page is unavailable, $it") }
        val body = page.body
        val block = body.entries.asReversed().firstNotNullOfOrNull { entry -> body.block(entry.id)?.takeIf { it.text } }
            ?: return refused("the page holds no text block")
        val started = SystemClock.elapsedRealtimeNanos()
        val text = " typed on the device, one keystroke at a time"
        for (character in text) {
            block.field.edit {
                append(character.toString())
                placeCursorAtEnd()
            }
            block.type(block.field.text.toString())
            block.title.settle()
        }
        val ms = (SystemClock.elapsedRealtimeNanos() - started) / 1e6
        Log.i(TAG, "drill type ${text.length} keystrokes ${"%.1f".format(ms)} ms")
    }

    /** Logs why the `type` step wrote nothing. */
    private fun refused(reason: String) {
        Log.i(TAG, "drill type refused: $reason")
    }

    /** A page titled [spec]'s part before `|` in the first shared space, its one block written the rest a keystroke at a time. */
    private suspend fun write(workspace: Workspace, spec: String) {
        val (title, text) = spec.split('|', limit = 2).takeIf { it.size == 2 }?.let { it[0] to it[1] } ?: return
        until { workspace.spaces.status != Pages.Status.LoadingFirstPage }
        val space = workspace.spaces.results.firstOrNull { !it.space.private }?.space?.id ?: return
        val client = workspace.client
        val page = client.mutation<String>("pages:create", mapOf("space" to space, "parent" to null, "after" to null, "title" to title))
        val block = client.mutation<String>(
            "blocks:insert",
            mapOf(
                "space" to space, "page" to page, "parent" to null, "after" to null, "type" to "paragraph",
                "props" to Body.defaults("paragraph"), "text" to "",
            ),
        )
        var shown = ""
        for (character in text) {
            val next = shown + character
            client.mutation<Unit?>("blocks:type", mapOf("id" to block, "text" to next, "base" to shown))
            shown = next
        }
        open(workspace, title)
    }

    /** The cursor at the end of [page]'s title; with [text], Enter there and [text] typed a key a frame. */
    private suspend fun title(page: PageModel, text: String) {
        val body = page.body
        val end = page.title.draft.length
        body.leading = TextRange(end)
        until { body.leading == null }
        if (text.isEmpty()) return
        for (key in listOf("\n") + text.map { it.toString() }) {
            val at = body.lead.selection.end
            val shown = body.lead.text.toString()
            body.typeLead(shown.substring(0, at) + key + shown.substring(at), at + key.length)
            suspendCancellableCoroutine { next -> Choreographer.getInstance().postFrameCallback { next.resume(Unit) } }
        }
    }

    /** Logs each shared space's pages as `title => block / block`, in the order their pages hold them. */
    private suspend fun dump(workspace: Workspace) {
        until { workspace.spaces.status != Pages.Status.LoadingFirstPage }
        val client = workspace.client
        val all = mapOf("numItems" to 200.0, "cursor" to null)
        for (entry in workspace.spaces.results.filter { !it.space.private }) {
            val pages = client.subscribe<PageResult<PageRow>>("pages:list", mapOf("space" to entry.space.id, "paginationOpts" to all)).first().getOrNull() ?: continue
            val shown = pages.page.map { page ->
                val outline = client.subscribe<List<OrderRow>>("pages:outline", mapOf("id" to page.id)).first()
                val blocks = client.subscribe<PageResult<BlockRow>>("pages:blocks", mapOf("id" to page.id, "paginationOpts" to all)).first()
                val refused = listOf(outline, blocks).mapNotNull { it.exceptionOrNull() }.firstOrNull()
                if (refused != null) return@map "${page.title} => <refused ${refused.message}>"
                val order = outline.getOrThrow().firstOrNull { it.parent == null }?.blocks
                    ?: return@map "${page.title} => <no outline>"
                val texts = blocks.getOrThrow().page.associate { it.id to it.content.text }
                "${page.title} => ${order.joinToString(" / ") { texts[it] ?: "<missing $it>" }}"
            }
            Log.i(TAG, "dump ${workspace.name(entry)}: ${shown.sorted().joinToString(" || ")}")
        }
    }

    /** Returns once [condition] holds, rechecked each time a state it read changes. */
    private suspend fun until(condition: () -> Boolean) {
        snapshotFlow(condition).first { it }
    }

    private const val TAG = "perf"

    /** The letters `exchange` appends, its `i`th write the `i`th of them, wrapping. */
    private const val LETTERS = "abcdefghijklmnopqrstuvwxyz"

    private val ALL = mapOf("numItems" to 200.0, "cursor" to null)

    /** The page size the harness's drills hold each list at, so a later read is the held one. */
    private val HELD = mapOf("numItems" to 64.0, "cursor" to null)

    /** The reads the drill holds for the app's life, by query and arguments. */
    private val held = HashMap<String, StateFlow<Result<*>?>>()
}
