package dev.convex.embedded.notes

import android.content.Context
import android.os.SystemClock
import android.util.Log
import android.view.Choreographer
import androidx.compose.foundation.text.input.placeCursorAtEnd
import androidx.compose.ui.text.TextRange
import dev.convex.android.SessionState
import java.util.UUID
import kotlin.coroutines.resume
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.filterIsInstance
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.mapNotNull
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.launch
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.serialization.json.JsonElement

object Drill {
    suspend fun run(app: NotesViewModel, activity: Context, steps: String) {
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

    private suspend fun step(app: NotesViewModel, activity: Context, step: String) {
        val (verb, rest) = step.split(':', limit = 2).let { it[0] to it.getOrNull(1).orEmpty() }
        if (verb == "signin") {
            app.create(rest, activity)
            val current = app.auth.value
            if (current is AuthPhase.SignInFailed) {
                Log.i(TAG, "drill signin ${current.failure.told}")
            }
            return
        }
        if (verb == "theme") {
            app.setAppearance(
                when (rest) {
                    "dark" -> Appearance.Dark
                    "light" -> Appearance.Light
                    else -> Appearance.System
                },
            )
            return
        }
        val workspace = app.auth.mapNotNull { (it as? AuthPhase.SignedIn)?.workspace }.first()
        if (verb == "state") {
            Log.i(
                TAG,
                "drill state sync ${app.connection.state.value::class.simpleName} " +
                    "spaces ${workspace.spaces.current::class.simpleName} ${workspace.spaces.current.failureOrNull} " +
                    "pins ${workspace.pins.current::class.simpleName} ${workspace.pins.current.failureOrNull} " +
                    "recent ${workspace.recent.current::class.simpleName} ${workspace.recent.current.failureOrNull} " +
                    "keys ${workspace.keys.current::class.simpleName} ${workspace.keys.current.failureOrNull} " +
                    "devices ${workspace.devices.current.failureOrNull}",
            )
            return
        }
        when (verb) {
            "seed" -> seed(workspace)
            "home" -> workspace.home()
            "open" -> open(workspace, rest)
            "slash" -> currentPage(workspace)?.let { page ->
                val block = page.body.entries.value.firstNotNullOfOrNull { entry ->
                    page.body.block(entry.id)?.takeIf { it.isText && it.type == "paragraph" }
                } ?: return
                page.body.requestFocus(FocusTarget.BlockAt(block.key, TextRange(block.field.text.length)))
                page.body.focus.first { it.block == block.key }
                page.body.openSlash(Body.Slash(block.key, block.field.text.length, ""))
            }
            "format" -> currentPage(workspace)?.let { page ->
                val block = page.body.entries.value.firstNotNullOfOrNull { entry ->
                    page.body.block(entry.id)?.takeIf { it.isText && it.field.text.length > 12 }
                } ?: return
                page.body.requestFocus(FocusTarget.BlockAt(block.key, TextRange(0, 9)))
            }
            "share" -> currentPage(workspace)?.openOverlay(PageOverlay.Share)
            "history" -> currentPage(workspace)?.let { page ->
                val revisions = page.revisions.state.mapNotNull { it.valueOrNull }.first()
                val chosen = revisions.page
                    .filter { it.status == "retained" }
                    .maxByOrNull { if (it.origin == "rejected") Double.MAX_VALUE else it.createdAt }
                    ?.revId
                workspace.go(Route.History(page.id, page.space, chosen))
            }
            "comments" -> currentPage(workspace)?.openComments()
            "icon" -> currentPage(workspace)?.openOverlay(PageOverlay.IconPicker)
            "tags" -> currentPage(workspace)?.openOverlay(PageOverlay.Tags())
            "search" -> {
                workspace.spaces.state.first { it !is QueryState.Asked }
                val model = SearchModel(workspace)
                model.type(rest)
                workspace.go(Route.Search(model))
            }
            "trash" -> workspace.openTrash(replace = true)
            "devices" -> workspace.go(Route.Devices, replace = true)
            "space" -> {
                workspace.spaces.state.first { it !is QueryState.Asked }
                workspace.spaces.value.orEmpty().firstOrNull { workspace.name(it) == rest }?.let {
                    workspace.go(Route.Space(it.space.id))
                }
            }
            "approve" -> workspace.requestApproval(rest)
            "add" -> workspace.openOverlay(WorkspaceOverlay.AddDevice)
            "members" -> {
                val current = workspace.route.filterIsInstance<Route.Space>().first()
                workspace.openOverlay(WorkspaceOverlay.ShareSpace(current.id))
            }
            "locked" -> workspace.go(Route.Locked, replace = true)
            "type" -> type(workspace)
            "write" -> write(workspace, rest)
            "focus" -> currentPage(workspace)?.let { page ->
                page.phase.first { it is PagePhase.Ready }
                val body = page.body
                val block = body.entries.value.asReversed().firstNotNullOfOrNull { entry ->
                    body.block(entry.id)?.takeIf { it.isText }
                } ?: return
                body.requestFocus(FocusTarget.BlockAt(block.key, TextRange(block.field.text.length)))
                body.focus.first { it.block == block.key }
            }
            "title" -> currentPage(workspace)?.let { page ->
                page.phase.first { it is PagePhase.Ready }
                title(page, rest)
            }
            "dump" -> dump(workspace)
            "request" -> {
                val keys = workspace.keys.state
                    .mapNotNull { it.valueOrNull }
                    .first { it.request != null || it.kind == LockKind.Unlocked }
                Log.i(TAG, "drill request ${keys.request ?: "none"}")
            }
            "unlock" -> Log.i(TAG, "drill unlock ${workspace.unlock(rest)}")
            "peers" -> {
                val rooms = workspace.client.peersFlow.first().joinToString(" | ") { room ->
                    "${room.audience}: " + room.members.joinToString(", ") { "${it.user} ${it.held}/${it.heard} via ${it.via ?: "none"}" }
                }
                Log.i(TAG, "drill peers session ${app.session.value} rooms $rooms")
            }
            "keys" -> {
                val report = workspace.client.keysFlow.first()
                val rings = report.keyrings.joinToString(" | ") {
                    "${it.table ?: "account"} ${it.principal} length ${it.length} generations ${it.generations} members ${it.members} split ${it.split}"
                }
                Log.i(
                    TAG,
                    "drill keys ${report.state} devices ${report.devices.size} waiting ${report.waiting} " +
                        "withheld ${report.withheld} unopened ${report.unopened} forged ${report.forged} rings $rings",
                )
            }
            "made" -> made(workspace, rest)
            "member" -> member(workspace, rest)
            "page" -> page(workspace, rest)
            "unlocked" -> workspace.keys.state.first { it.valueOrNull?.kind == LockKind.Unlocked }
            "online" -> app.connection.state.first { it is SyncState.Online }
            "idle" -> app.connection.state.first { it.isOnlineIdle }
            "offline" -> app.connection.state.first { it.isOffline }
            "linked" -> {
                app.session.first { (it as? SessionState.Open)?.links?.let { n -> n >= 1 } == true }
                workspace.client.peersFlow.first { it.isNotEmpty() }
            }
            "roomed" -> {
                app.session.first { it is SessionState.Open }
                workspace.client.peersFlow.first { rooms -> rooms.any { it.members.isNotEmpty() } }
            }
            "exchange" -> exchange(workspace, rest)
            "newspace" -> {
                workspace.createSpace(isPrivate = false, title = rest)
                workspace.spaces.state.first { state ->
                    state.valueOrNull.orEmpty().any { workspace.name(it) == rest } || state.failureOrNull != null
                }
                workspace.spaces.value.orEmpty().firstOrNull { workspace.name(it) == rest }?.let {
                    workspace.go(Route.Space(it.space.id), replace = true)
                }
            }
        }
    }

    private fun currentPage(workspace: Workspace): PageModel? =
        when (val route = workspace.route.value) {
            is Route.Page -> workspace.page(route.id, route.space)
            is Route.History -> workspace.page(route.id, route.space)
            else -> null
        }

    private suspend fun open(workspace: Workspace, title: String) {
        val (space, id) = titled(workspace, title)
        holdRaw(workspace, "pages:get", mapOf("id" to id.raw))
        holdOutline(workspace, id)
        holdBlocks(workspace, id)
        workspace.go(Route.Page(id, space), replace = true)
        val page = combine(workspace.spaces.state, workspace.space(space).heldFlow()) { _, _ ->
            workspace.page(id, space)
        }.filterNotNull().first()
        page.phase.first { it !is PagePhase.Asked }
    }

    private suspend fun titled(workspace: Workspace, title: String): Pair<SpaceId, PageId> {
        val entries = workspace.spaces.state.map { it.valueOrNull.orEmpty() }.first { it.isNotEmpty() }
        val flows = entries.map { entry ->
            workspace.space(entry.space.id).pages.state.map { state ->
                state.items.firstOrNull { it.name == title && it.trashedAt == null }?.let { entry.space.id to it.id }
            }
        }
        return combine(flows) { matches -> matches.firstNotNullOfOrNull { it } }.filterNotNull().first()
    }

    private suspend fun firstBlock(workspace: Workspace, id: PageId): BlockRow =
        holdBlocks(workspace, id).unwrapBlocks().mapNotNull { it.page.firstOrNull() }.first()

    private fun holdRaw(workspace: Workspace, name: String, args: Map<String, Any?>): Flow<JsonElement> =
        heldJson.getOrPut("$name $args") {
            workspace.client.subscribe<JsonElement>(name, args).stateIn(workspace.scope, SharingStarted.Eagerly, null)
        }.mapNotNull { it?.getOrNull() }

    private fun holdOutline(workspace: Workspace, id: PageId): Flow<List<OrderRow>> {
        val args = mapOf("id" to id.raw)
        return heldOutlines.getOrPut("pages:outline $args") {
            workspace.client.subscribe<List<OrderRow>>("pages:outline", args)
                .stateIn(workspace.scope, SharingStarted.Eagerly, null)
        }.mapNotNull { it?.getOrNull() }
    }

    private fun holdBlocks(workspace: Workspace, id: PageId): StateFlow<Result<PageResult<BlockRow>>?> {
        val args = mapOf("id" to id.raw, "paginationOpts" to HELD)
        return heldBlocks.getOrPut("pages:blocks $args") {
            workspace.client.subscribe<PageResult<BlockRow>>("pages:blocks", args)
                .stateIn(workspace.scope, SharingStarted.Eagerly, null)
        }
    }

    private fun Flow<Result<PageResult<BlockRow>>?>.unwrapBlocks(): Flow<PageResult<BlockRow>> =
        mapNotNull { it?.getOrNull() }

    private fun letters(row: BlockRow): Int = row.content.text.count { it in 'a'..'z' }

    private suspend fun made(workspace: Workspace, spec: String) {
        val (kind, name) = spec.split('|', limit = 2).takeIf { it.size == 2 }?.let { it[0] to it[1] } ?: return
        workspace.spaces.state.first { it !is QueryState.Asked }
        workspace.createSpace(isPrivate = kind == "private", title = name)
        workspace.spaces.state.first { state ->
            state.valueOrNull.orEmpty().any { workspace.name(it) == name } || state.failureOrNull != null
        }
    }

    /**
     * `member:<space>|<user>|<name>|<role>` adds the user `user` to the space of that name from this
     * device, whose own insert owes the keyring's `Add`, or lists the user unverified until a pin
     * fits (docs/spec/sync/keys.yaml, Added).
     */
    private suspend fun member(workspace: Workspace, spec: String) {
        val parts = spec.split('|', limit = 4).takeIf { it.size == 4 } ?: return
        val space = workspace.spaces.state
            .mapNotNull { state -> state.valueOrNull.orEmpty().firstOrNull { workspace.name(it) == parts[0] }?.space?.id }
            .first()
        val id = workspace.client.mutation<JsonElement>(
            "members:create",
            mapOf("space" to space.raw, "user" to parts[1], "name" to parts[2], "role" to parts[3]),
        )
        Log.i(TAG, "drill member $id")
    }

    private suspend fun page(workspace: Workspace, spec: String) {
        val parts = spec.split('|', limit = 3).takeIf { it.size == 3 } ?: return
        val space = workspace.spaces.state
            .mapNotNull { state -> state.valueOrNull.orEmpty().firstOrNull { workspace.name(it) == parts[0] }?.space?.id }
            .first()
        val client = workspace.client
        val pageId = client.mutation<PageId>(
            "pages:create",
            mapOf("space" to space.raw, "parent" to null, "after" to null, "title" to parts[1]),
        )
        client.mutation<BlockId>(
            "blocks:insert",
            mapOf(
                "space" to space.raw,
                "page" to pageId.raw,
                "parent" to null,
                "after" to null,
                "key" to UUID.randomUUID().toString(),
                "type" to "paragraph",
                "props" to Body.defaults("paragraph"),
                "text" to parts[2],
            ),
        )
        holdRaw(workspace, "pages:get", mapOf("id" to pageId.raw))
        holdOutline(workspace, pageId)
        holdBlocks(workspace, pageId)
    }

    private suspend fun exchange(workspace: Workspace, spec: String) = coroutineScope {
        val parts = spec.split('|').takeIf { it.size == 4 } ?: return@coroutineScope
        val count = parts[2].toInt()
        val gap = parts[3].toLong()
        val client = workspace.client
        val (ownSpace, own) = titled(workspace, parts[0])
        val other = titled(workspace, parts[1]).second
        val block = firstBlock(workspace, own)
        firstBlock(workspace, other)
        val seen = CompletableDeferred<Unit>()
        workspace.scope.launch {
            var shown = -1
            holdBlocks(workspace, other).unwrapBlocks()
                .mapNotNull { blocks -> blocks.page.firstOrNull()?.let(::letters) }
                .collect { countLetters ->
                    if (seen.isCompleted) {
                        if (countLetters != shown) Log.i(TAG, "drill shows $countLetters")
                        shown = countLetters
                    } else if (countLetters > shown) {
                        shown = countLetters
                        Log.i(TAG, "drill saw $countLetters")
                        if (countLetters >= count) seen.complete(Unit)
                    }
                }
        }
        val rooms = workspace.scope.launch {
            workspace.client.peersFlow
                .map { report -> report.flatMap { room -> room.members.map { "${it.held}/${it.heard}" } }.joinToString(" ") }
                .distinctUntilChanged()
                .collect { line ->
                    val args = mapOf("id" to other.raw, "paginationOpts" to HELD)
                    val watch = heldBlocks["pages:blocks $args"]?.value?.getOrNull()?.page?.firstOrNull()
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
            Log.i(TAG, "drill wrote ${at + 1}")
            client.mutation<Unit?>(
                "blocks:type",
                mapOf("space" to ownSpace.raw, "block" to block.key, "text" to next, "base" to text),
            )
            text = next
            if (at + 1 < count) delay(gap)
        }
        seen.await()
        rooms.cancel()
    }

    private suspend fun seed(workspace: Workspace) {
        workspace.spaces.state.first { it !is QueryState.Asked }
        val client = workspace.client
        for (title in listOf("Launch plan", "Roadmap")) {
            for (each in workspace.spaces.value.orEmpty()) {
                val space = workspace.space(each.space.id)
                space.pages.state.first { it !is PagesState.LoadingFirst }
                space.pages.results.firstOrNull { it.name == title }?.let {
                    if (it.id !in workspace.pinned.value) {
                        client.mutation<Boolean>("local/pins:toggle", mapOf("page" to it.id.raw))
                    }
                }
            }
        }
        if (workspace.spaces.value.orEmpty().any { it.space.isPrivate }) return
        val journal = client.mutation<SpaceId>("spaces:create", mapOf("kind" to "private", "name" to "Journal"))
        val entry = client.mutation<PageId>(
            "pages:create",
            mapOf(
                "space" to journal.raw,
                "parent" to null,
                "after" to null,
                "title" to "Morning pages",
                "icon" to "🌱",
            ),
        )
        client.mutation<BlockId>(
            "blocks:insert",
            mapOf(
                "space" to journal.raw,
                "page" to entry.raw,
                "parent" to null,
                "after" to null,
                "key" to UUID.randomUUID().toString(),
                "type" to "paragraph",
                "props" to Body.defaults("paragraph"),
                "text" to "Only my devices can read this.",
            ),
        )
    }

    private suspend fun type(workspace: Workspace) {
        val page = currentPage(workspace) ?: return refused("no page is shown")
        val phase = page.phase.first { it !is PagePhase.Asked }
        if (phase is PagePhase.Unavailable) return refused("the page is unavailable, ${phase.failure}")
        val body = page.body
        val block = body.entries.value.asReversed().firstNotNullOfOrNull { entry ->
            body.block(entry.id)?.takeIf { it.isText }
        } ?: return refused("the page holds no text block")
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

    private fun refused(reason: String) {
        Log.i(TAG, "drill type refused: $reason")
    }

    private suspend fun write(workspace: Workspace, spec: String) {
        val (title, text) = spec.split('|', limit = 2).takeIf { it.size == 2 }?.let { it[0] to it[1] } ?: return
        workspace.spaces.state.first { it !is QueryState.Asked }
        val space = workspace.spaces.value.orEmpty().firstOrNull { !it.space.isPrivate }?.space?.id ?: return
        val client = workspace.client
        val pageId = client.mutation<PageId>(
            "pages:create",
            mapOf("space" to space.raw, "parent" to null, "after" to null, "title" to title),
        )
        val key = UUID.randomUUID().toString()
        client.mutation<BlockId>(
            "blocks:insert",
            mapOf(
                "space" to space.raw,
                "page" to pageId.raw,
                "parent" to null,
                "after" to null,
                "key" to key,
                "type" to "paragraph",
                "props" to Body.defaults("paragraph"),
                "text" to "",
            ),
        )
        var shown = ""
        for (character in text) {
            val next = shown + character
            client.mutation<Unit?>("blocks:type", mapOf("space" to space.raw, "block" to key, "text" to next, "base" to shown))
            shown = next
        }
        open(workspace, title)
    }

    private suspend fun title(page: PageModel, text: String) {
        val body = page.body
        val end = page.title.draft.length
        body.requestFocus(FocusTarget.TitleAt(end))
        body.focusTarget.first { it == null }
        if (text.isEmpty()) return
        page.typeTitle(page.titleField.text.toString() + "\n", end + 1)
        val firstBlockId = body.focus.mapNotNull { it.block }.first()
        val block = body.block(firstBlockId) ?: return
        for (character in text) {
            block.field.edit {
                append(character.toString())
                placeCursorAtEnd()
            }
            block.type(block.field.text.toString())
            suspendCancellableCoroutine { next ->
                Choreographer.getInstance().postFrameCallback { next.resume(Unit) }
            }
        }
    }

    private suspend fun dump(workspace: Workspace) {
        workspace.spaces.state.first { it !is QueryState.Asked }
        val client = workspace.client
        val all = mapOf("numItems" to 200.0, "cursor" to null)
        for (entry in workspace.spaces.value.orEmpty().filter { !it.space.isPrivate }) {
            val pages = client.subscribe<PageResult<PageRow>>(
                "pages:list",
                mapOf("space" to entry.space.id.raw, "paginationOpts" to all),
            ).first().getOrNull()?.page ?: continue
            val shown = pages.map { page ->
                val outline = client.subscribe<List<OrderRow>>("pages:outline", mapOf("id" to page.id.raw)).first()
                val blocks = client.subscribe<PageResult<BlockRow>>(
                    "pages:blocks",
                    mapOf("id" to page.id.raw, "paginationOpts" to all),
                ).first()
                val refused = listOf(outline, blocks).mapNotNull { it.exceptionOrNull() }.firstOrNull()
                if (refused != null) return@map "${page.name} => <refused ${refused.message}>"
                val order = outline.getOrThrow().firstOrNull { it.parent == null }?.blocks
                    ?: return@map "${page.name} => <no outline>"
                val texts = blocks.getOrThrow().page.associate { it.id to it.content.text }
                "${page.name} => ${order.joinToString(" / ") { texts[it] ?: "<missing ${it.raw}>" }}"
            }
            Log.i(TAG, "dump ${workspace.name(entry)}: ${shown.sorted().joinToString(" || ")}")
        }
    }

    private const val TAG = "perf"
    private const val LETTERS = "abcdefghijklmnopqrstuvwxyz"
    private val HELD = mapOf("numItems" to 64.0, "cursor" to null)

    private val heldJson = HashMap<String, StateFlow<Result<JsonElement>?>>()
    private val heldOutlines = HashMap<String, StateFlow<Result<List<OrderRow>>?>>()
    private val heldBlocks = HashMap<String, StateFlow<Result<PageResult<BlockRow>>?>>()
}
