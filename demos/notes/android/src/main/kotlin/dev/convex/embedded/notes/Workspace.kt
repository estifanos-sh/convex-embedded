package dev.convex.embedded.notes

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.mutableStateSetOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import dev.convex.android.EmbeddedErrorCode
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive

/** Where the main pane is: the top of the navigation stack. */
sealed interface Route {
    data object Home : Route

    data class Space(val id: String) : Route

    data class Page(val id: String, val space: String) : Route

    data class History(val id: String, val space: String) : Route

    data object Search : Route

    data object Trash : Route

    data object Devices : Route

    data object Locked : Route

    /** An invite link opened, by the text after its `#` (`demos/notes/web/src/join.tsx`). */
    data class Join(val text: String) : Route
}

/** A snackbar's message, with the one action it offers. */
/** A snackbar's message and its one action; a [lasting] one stays until the next notice replaces it. */
data class Notice(val message: String, val action: String? = null, val lasting: Boolean = false, val run: (() -> Unit)? = null)

/** A write of a page the deployment refused, as Home's card tells it until it is reviewed or put off. */
data class Refusal(val page: String, val space: String, val title: String, val revision: Revision)

/**
 * One signed-in user's workspace: their spaces and each one's page tree, this device's favorites
 * and recent pages, the device's keys, the pages opened, and where the screen is.
 */
/** [user] is the signed-in Convex Auth user, as a `members` row names them. */
class Workspace(val app: AppModel, val user: String, val name: String) {
    val client = app.client
    val scope = app.scope

    val spaces = client.pages<SpaceEntry>(scope, "spaces:list", numItems = 32.0) { it.space.id }.whole()
    val pins = client.pages<PageRow>(scope, "local/pins:pinned", numItems = 64.0) { it.id }
    val recent = client.pages<Visit>(scope, "local/recent:list", numItems = 8.0) { it.page.id }
    val keys = client.live<KeysState>(scope, "_embedded/keys:state")
    val devices = client.live<List<DeviceRow>>(scope, "_embedded/keys:devices")

    /** The navigation stack; empty is Home. */
    val stack = mutableStateListOf<Route>()
    var notice by mutableStateOf<Notice?>(null)
    var refusal by mutableStateOf<Refusal?>(null)

    /** A new device's request read by the camera or NFC, waiting on the approval sheet. */
    var approving by mutableStateOf<String?>(null)

    /** The add-a-device sheet, open over Devices. */
    var adding by mutableStateOf(false)

    /** The space whose members are open, in their full-screen dialog. */
    var sharing by mutableStateOf<String?>(null)
    private var wasLocked: Boolean? = null
    var creating by mutableStateOf(false)
        private set

    private val models = HashMap<String, SpaceModel>()
    private val opened = HashMap<String, PageModel>()
    private val joins = HashMap<String, JoinModel>()
    var search: SearchModel? by mutableStateOf(null)
        private set
    var trash: TrashModel? by mutableStateOf(null)
        private set

    val route: Route
        get() = stack.lastOrNull() ?: Route.Home

    val locked: Boolean
        get() = keys.value?.locked == true

    init {
        keys.changed = {
            val locked = keys.value?.locked
            if (wasLocked == true && locked == false) notice = Notice("Added. Your sealed spaces are arriving.")
            if (locked != null) wasLocked = locked
        }
    }

    /** This device's key, as `keys.devices` names it, once that list answers. */
    val device: String?
        get() = devices.value?.firstOrNull { it.current }?.device

    /** [space] as the list holds it, else as `spaces:get` answers it, such as a space just made. */
    fun entry(space: String): SpaceEntry? = spaces.results.firstOrNull { it.space.id == space } ?: space(space).held()

    fun space(id: String): SpaceModel = models.getOrPut(id) { SpaceModel(this, id) }

    /**
     * A space's name: a shared space's comes with `spaces:list`; a private one's sealed name, which
     * that list leaves out, with `spaces:name`, waiting for that space alone.
     */
    fun name(entry: SpaceEntry): String = entry.name?.shown ?: space(entry.space.id).sealedName().orEmpty()

    /**
     * The page [id] of [space], null until the space's kind is known: a page writes plain or sealed
     * by it, and a guess would write a private page in plaintext.
     */
    fun page(id: String, space: String): PageModel? =
        opened[id] ?: entry(space)?.let { entry -> PageModel(this, id, space, entry.space.private).also { opened[id] = it } }

    val pinned: Set<String>
        get() = pins.results.mapTo(HashSet()) { it.id }

    /** Goes to [route]: on top of the stack, or, with [replace], as the stack's only screen. */
    fun go(route: Route, replace: Boolean = false) {
        if (route is Route.Page) {
            scope.launch { quiet { client.mutation("local/recent:visit", mapOf("page" to route.id, "at" to System.currentTimeMillis().toDouble())) } }
        }
        if (route == Route.Search && search == null) search = SearchModel(this)
        if (route == Route.Trash && trash == null) trash = TrashModel(this)
        if (route is Route.Space) space(route.id)
        if (replace) stack.clear()
        if (stack.lastOrNull() != route) stack.add(route)
    }

    fun back() {
        val left = stack.removeLastOrNull()
        if (left == Route.Search && Route.Search !in stack) {
            search?.close()
            search = null
        }
        if (left == Route.Trash && Route.Trash !in stack) {
            trash?.close()
            trash = null
        }
        if (left is Route.Join && left !in stack) joins.remove(left.text)?.close()
    }

    /** A new page in [space] under [parent], after its last subpage, opened. */
    suspend fun createPage(space: String, parent: String?, replace: Boolean) {
        val tree = entry(space)?.let { space(space).tree(it) }
        val after = tree?.last(parent)
        val id = call<String>("pages:create", mapOf("space" to space, "parent" to parent, "after" to after, "title" to "")) ?: return
        go(Route.Page(id, space), replace)
    }

    /**
     * A new space named [title], the caller its owner, holding no page: its id, null when refused.
     * A private space's name is sealed, so it is created unnamed and named by the call after, once
     * its keyring stands.
     */
    suspend fun createSpace(private: Boolean, title: String): String? {
        if (creating) return null
        creating = true
        try {
            val space = call<String>("spaces:create", mapOf("kind" to if (private) "private" else "shared", "name" to if (private) "" else title)) ?: return null
            if (private) seal(space, title)
            return space
        } finally {
            creating = false
        }
    }

    /**
     * Seals [space]'s [name] once this device holds the rows `spaces:seal` reads: the space with its
     * membership, and its name row. A call with a sealed argument is never handed to the deployment
     * to decide (docs/spec/fields/sealed.yaml, Unkeyed), so on rows not held it refuses and the name
     * stays unsealed; a refusal stays on screen until the next notice.
     */
    private suspend fun seal(space: String, name: String) {
        val model = space(space)
        snapshotFlow { (entry(space) != null && model.nameRow() != null) || model.failure != null }.first { it }
        val failure = model.failure
        if (failure != null) {
            notice = Notice("This space’s name wasn’t sealed. ${failure.told}", lasting = true)
            return
        }
        try {
            client.mutation("spaces:seal", mapOf("space" to space, "sealed" to name))
        } catch (error: CancellationException) {
            throw error
        } catch (error: Exception) {
            notice = Notice("This space’s name wasn’t sealed. ${explain(error).told}", lasting = true)
        }
    }

    suspend fun pin(page: String) {
        call<Boolean>("local/pins:toggle", mapOf("page" to page))
    }

    suspend fun trashPage(page: String) {
        if (run("pages:trash", mapOf("id" to page))) {
            stack.removeAll { it is Route.Page && it.id == page }
            notice = Notice("Moved to Trash")
        }
    }

    suspend fun restore(page: String) = run("pages:restore", mapOf("id" to page))

    suspend fun purge(page: String) = run("pages:purge", mapOf("id" to page))

    /** Moves [page] one [step] in its space's tree: up or down among its siblings, into the one above, or out of its parent. */
    suspend fun move(space: String, page: String, step: PageTree.Step) {
        val entry = entry(space) ?: return
        val (parent, after) = space(space).tree(entry).moved(page, step) ?: return
        run("pages:move", mapOf("id" to page, "parent" to parent, "after" to after))
    }

    suspend fun unlock(value: String): Boolean = run("_embedded/keys:unlock", mapOf("value" to value.trim()))

    suspend fun removeDevice(device: String) = run("_embedded/keys:remove", mapOf("device" to device))

    /**
     * Shares a link to [space] whose opener joins as [role] (docs/spec/sync/keys.yaml, Invited):
     * `keys.invite` presents the platform's share sheet carrying `<origin>/join#<text>` and answers
     * the token, under which the app's `invites` row is written, and the link, answered here for a
     * code to scan. A refusal is thrown, for the share sheet to say.
     */
    suspend fun invite(space: String, role: String): String {
        val invite = client.mutation<Invite>("_embedded/keys:invite", mapOf("audience" to space, "url" to "${BuildConfig.LINK_ORIGIN}/join"))
        client.mutation("invites:create", mapOf("space" to space, "token" to invite.token, "role" to role))
        return invite.link
    }

    /** The invite link whose text is [text], opened once however often its screen is shown. */
    fun joining(text: String): JoinModel = joins.getOrPut(text) { JoinModel(this, text) }

    fun reopen() {
        spaces.reopen()
        pins.reopen()
        recent.reopen()
        keys.reopen()
        devices.reopen()
        models.values.forEach { it.reopen() }
        opened.values.forEach { it.reopen() }
        joins.values.forEach { it.reopen() }
        search?.reopen()
        trash?.reopen()
    }

    fun close() {
        spaces.close()
        pins.close()
        recent.close()
        keys.close()
        devices.close()
        models.values.forEach { it.close() }
        opened.values.forEach { scope.launch { it.close() } }
        joins.values.forEach { it.close() }
        search?.close()
        trash?.close()
    }

    /** Runs the mutation [name], its failure shown as a notice; whether it ran. */
    suspend fun run(name: String, args: Map<String, Any?>): Boolean =
        try {
            client.mutation(name, args)
            true
        } catch (error: CancellationException) {
            throw error
        } catch (error: Exception) {
            notice = Notice(explain(error).told)
            false
        }

    /** Runs the mutation [name] for its answer, its failure shown as a notice. */
    suspend inline fun <reified T> call(name: String, args: Map<String, Any?>): T? =
        try {
            client.mutation<T>(name, args)
        } catch (error: CancellationException) {
            throw error
        } catch (error: Exception) {
            notice = Notice(explain(error).told)
            null
        }

    private suspend fun quiet(block: suspend () -> Unit) {
        try {
            block()
        } catch (error: CancellationException) {
            throw error
        } catch (_: Exception) {
        }
    }
}

/** What a failed call says to a person: a refusal by its meaning, else its code under Details. */
fun explain(error: Throwable): Failure =
    when (appCode(error)) {
        "LOCKED" -> Failure.Said("This page is locked. Unlock it from its menu to edit it.")
        "FORBIDDEN" -> Failure.Said("You can only read this space. Ask an owner to make you an editor.")
        "NOT_FOUND" -> Failure.Said("This was deleted on another device.")
        "ALREADY_MEMBER" -> Failure.Said("They’re already a member of this space.")
        "LAST_OWNER" -> Failure.Said("A space needs an owner. Make someone else an owner first.")
        "INVALID_TAG" -> Failure.Said("A tag is 1 to 32 characters. Shorten it and try again.")
        "INVALID_NAME" -> Failure.Said("Type a name.")
        "INVALID_CODE" -> Failure.Said("That link couldn’t be made. Try again.")
        "UNAUTHENTICATED" -> Failure.Said("You’re signed out. Sign in again to continue.")
        else -> when (codeOf(error)) {
            EmbeddedErrorCode.UNHELD -> Failure.Said("This needs the internet. It works once you’re back online.")
            EmbeddedErrorCode.OFFLINE -> Failure.Said("You’re offline. Try again once you’re back online.")
            EmbeddedErrorCode.INVALID_ARGUMENT -> Failure.Said("That code isn’t for this account. Check it and try again.")
            EmbeddedErrorCode.REJECTED -> Failure.Said("The server checked it again when it arrived and turned it down.")
            EmbeddedErrorCode.INADMISSIBLE -> Failure.Said("It was larger than one save can hold.")
            EmbeddedErrorCode.REPLAY_RECLAIMED -> Failure.Said("It waited offline longer than the server keeps its place.")
            else -> Failure.Unsaid(appCode(error) ?: codeOf(error)?.code)
        }
    }

/** Reads every page of [this] as it answers: the sidebar shows whole trees, never a part. */
fun <Item> Pages<Item>.whole(then: (() -> Unit)? = null): Pages<Item> {
    changed = {
        if (status == Pages.Status.CanLoadMore) loadMore()
        then?.invoke()
    }
    return this
}

/** One space as the sidebar holds it: every page of it, and which subtrees are folded. */
class SpaceModel(private val workspace: Workspace, val id: String) {
    val pages = workspace.client.pages<PageRow>(workspace.scope, "pages:list", mapOf("space" to id), 64.0) { it.id }.whole()
    private var named: Live<NameRow?>? = null
    private var got: Live<SpaceEntry>? = null
    val collapsed = mutableStateSetOf<String>()

    fun tree(entry: SpaceEntry): PageTree = PageTree(entry.space.pages, pages.results.associateBy { it.id }, collapsed)

    fun toggle(page: String) {
        if (!collapsed.remove(page)) collapsed.add(page)
    }

    /** A private space's sealed name, held from its first read on; null while it loads. */
    fun sealedName(): String? = nameRow()?.shown

    /** This space's name row, held from its first read on; null while it loads. */
    fun nameRow(): NameRow? {
        val live = named ?: workspace.client.live<NameRow?>(workspace.scope, "spaces:name", mapOf("id" to id)).also { named = it }
        return live.value
    }

    /** This space as `spaces:get` answers it, held from its first read on; null while it loads. */
    fun held(): SpaceEntry? {
        val live = got ?: workspace.client.live<SpaceEntry>(workspace.scope, "spaces:get", mapOf("id" to id)).also { got = it }
        return live.value
    }

    /** Why this space's own reads stopped, when one did. */
    val failure: Failure?
        get() = got?.failure ?: named?.failure

    fun reopen() {
        pages.reopen()
        named?.reopen()
        got?.reopen()
    }

    fun close() {
        pages.close()
        named?.close()
        got?.close()
    }
}

/**
 * One search over every space: a shared space's titles and block text through its search
 * indexes, a private space's titles on the device, which alone reads them
 * (`demos/notes/lib/workspace.ts`, `opened`).
 */
class SearchModel(private val workspace: Workspace) {
    sealed interface Result {
        val space: String

        data class Page(val page: PageRow, override val space: String) : Result

        data class Text(val hit: Hit, val snippet: Snippet, override val space: String) : Result
    }

    var query by mutableStateOf("")
        private set
    private var titles: List<Pair<String, Pages<PageRow>>> = emptyList()
    private var bodies: List<Pair<String, Pages<Hit>>> = emptyList()

    fun type(next: String) {
        if (next == query) return
        query = next
        close()
        val words = next.trim()
        if (words.isEmpty()) return
        val shared = workspace.spaces.results.filter { !it.space.private }.map { it.space.id }
        titles = shared.map { space ->
            space to workspace.client.pages<PageRow>(workspace.scope, "pages:search", mapOf("space" to space, "query" to words), 16.0) { it.id }
        }
        bodies = shared.map { space ->
            space to workspace.client.pages<Hit>(workspace.scope, "blocks:search", mapOf("space" to space, "query" to words), 16.0) { it.id }
        }
    }

    /** Whether no space has answered yet. */
    val loading: Boolean
        get() = query.isNotBlank() && (titles + bodies).isNotEmpty() && (titles + bodies).all { it.second.status == Pages.Status.LoadingFirstPage }

    val pages: List<Result.Page>
        get() {
            val words = query.lowercase().split(Regex("\\s+")).filter { it.isNotEmpty() }
            if (words.isEmpty()) return emptyList()
            val shared = titles.flatMap { (space, found) -> found.results.filter { it.trashedAt == null }.map { Result.Page(it, space) } }
            val private = workspace.spaces.results.filter { it.space.private }.flatMap { entry ->
                workspace.space(entry.space.id).pages.results.filter { page ->
                    val held = page.name.lowercase().split(Regex("\\s+"))
                    page.trashedAt == null && words.all { word -> held.any { it.startsWith(word) } }
                }.map { Result.Page(it, entry.space.id) }
            }
            return shared + private
        }

    val texts: List<Result.Text>
        get() = bodies.flatMap { (space, found) -> found.results.map { Result.Text(it, Snippet.of(it.text, query), space) } }

    /** The title of the page a block hit lies in, from its space's loaded pages. */
    fun title(hit: Result.Text): String =
        workspace.space(hit.space).pages.results.firstOrNull { it.id == hit.hit.page }?.name.orEmpty()

    fun reopen() = (titles + bodies).forEach { it.second.reopen() }

    fun close() {
        (titles + bodies).forEach { it.second.close() }
        titles = emptyList()
        bodies = emptyList()
    }
}

/** The trash of every space, the most recently trashed first. */
class TrashModel(workspace: Workspace) {
    private val spaces = workspace.spaces.results.map { entry ->
        entry to workspace.client.pages<PageRow>(workspace.scope, "pages:trashed", mapOf("space" to entry.space.id), 64.0) { it.id }.whole()
    }

    val loading: Boolean
        get() = spaces.any { it.second.status == Pages.Status.LoadingFirstPage }

    val rows: List<Pair<SpaceEntry, PageRow>>
        get() = spaces.flatMap { (entry, pages) -> pages.results.map { entry to it } }.sortedByDescending { it.second.trashedAt ?: 0.0 }

    fun reopen() = spaces.forEach { it.second.reopen() }

    fun close() = spaces.forEach { it.second.close() }
}

/** Why a revision was refused, as one sentence in a person's words: never the code itself. */
fun Revision.reason(): String {
    val code = ((data as? JsonObject)?.get("code") as? JsonPrimitive)?.takeIf { it.isString }?.content
    return when (code) {
        "LOCKED" -> "The page was locked before it arrived."
        "FORBIDDEN" -> "You could only read this space by the time it arrived."
        "MOVED" -> "Another edit moved it first."
        "NOT_FOUND" -> "The page was deleted before it arrived."
        else -> "The server didn’t accept it."
    }
}
