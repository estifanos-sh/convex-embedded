package dev.convex.embedded.notes

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.mutableStateSetOf
import androidx.compose.runtime.setValue
import dev.convex.android.EmbeddedErrorCode
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive

/** Where the main pane is: the top of the navigation stack. */
sealed interface Route {
    data object Home : Route

    data class Page(val id: String, val space: String) : Route

    data object Search : Route

    data object Trash : Route

    data object Settings : Route

    data object Locked : Route
}

/** A short message over the screen, with the one action it offers. */
data class Notice(val message: String, val refused: Boolean = false, val action: String? = null, val run: (() -> Unit)? = null)

/**
 * One signed-in user's workspace: their spaces and each one's page tree, this device's favorites
 * and recent pages, the device's keys, the pages opened, and where the screen is.
 */
class Workspace(val app: AppModel, val name: String) {
    val client = app.client
    val scope = app.scope

    /** The signed-in principal, as a `members` row names it. */
    val user = SignIn.principal(name)

    val spaces = client.pages<SpaceEntry>(scope, "spaces:list", numItems = 32.0) { it.space.id }.whole()
    val pins = client.pages<PageRow>(scope, "local/pins:pinned", numItems = 64.0) { it.id }
    val recent = client.pages<Visit>(scope, "local/recent:list", numItems = 8.0) { it.page.id }
    val keys = client.live<KeysState>(scope, "_embedded/keys:state")
    val devices = client.live<List<DeviceRow>>(scope, "_embedded/keys:devices")

    /** The navigation stack; empty is Home. */
    val stack = mutableStateListOf<Route>()
    var notice by mutableStateOf<Notice?>(null)
    var creating by mutableStateOf(false)
        private set

    private val models = HashMap<String, SpaceModel>()
    private val opened = HashMap<String, PageModel>()
    var search: SearchModel? by mutableStateOf(null)
        private set
    var trash: TrashModel? by mutableStateOf(null)
        private set

    val route: Route
        get() = stack.lastOrNull() ?: Route.Home

    val locked: Boolean
        get() = keys.value?.locked == true

    fun entry(space: String): SpaceEntry? = spaces.results.firstOrNull { it.space.id == space }

    fun space(id: String): SpaceModel = models.getOrPut(id) { SpaceModel(this, id) }

    /**
     * A space's name: a shared space's comes with `spaces:list`; a private one's sealed home title,
     * which that list leaves out, with the space's own `pages:list`, waiting for that space alone.
     */
    fun name(entry: SpaceEntry): String =
        entry.home?.name ?: entry.space.home?.let { home -> space(entry.space.id).pages.results.firstOrNull { it.id == home }?.name }.orEmpty()

    fun page(id: String, space: String): PageModel =
        opened.getOrPut(id) { PageModel(this, id, space, entry(space)?.space?.private ?: false) }

    val pinned: Set<String>
        get() = pins.results.mapTo(HashSet()) { it.id }

    /** Goes to [route]: on top of the stack, or, with [replace], as the stack's only screen. */
    fun go(route: Route, replace: Boolean = false) {
        if (route is Route.Page) {
            scope.launch { quiet { client.mutation("local/recent:visit", mapOf("page" to route.id, "at" to System.currentTimeMillis().toDouble())) } }
        }
        if (route == Route.Search && search == null) search = SearchModel(this)
        if (route == Route.Trash && trash == null) trash = TrashModel(this)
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
    }

    /** A new page in [space] under [parent], after its last subpage, opened. */
    suspend fun createPage(space: String, parent: String?, replace: Boolean) {
        val tree = entry(space)?.let { space(space).tree(it) }
        val after = tree?.last(parent)
        val id = call<String>("pages:create", mapOf("space" to space, "parent" to parent, "after" to after, "title" to "")) ?: return
        go(Route.Page(id, space), replace)
    }

    /**
     * A new space named [title], the caller its owner. A private space's name is sealed, so it is
     * created unnamed and named by the call after, once its keyring stands.
     */
    suspend fun createSpace(private: Boolean, title: String) {
        if (creating) return
        creating = true
        try {
            val made = call<Created>("spaces:create", mapOf("kind" to if (private) "private" else "shared", "title" to if (private) "" else title)) ?: return
            if (private) run("pages:sealTitle", mapOf("space" to made.space, "id" to made.home, "sealed" to title))
        } finally {
            creating = false
        }
    }

    @kotlinx.serialization.Serializable
    private data class Created(val space: String, val home: String)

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

    fun reopen() {
        spaces.reopen()
        pins.reopen()
        recent.reopen()
        keys.reopen()
        devices.reopen()
        models.values.forEach { it.reopen() }
        opened.values.forEach { it.reopen() }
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
            notice = Notice(explain(error), refused = true)
            false
        }

    /** Runs the mutation [name] for its answer, its failure shown as a notice. */
    suspend inline fun <reified T> call(name: String, args: Map<String, Any?>): T? =
        try {
            client.mutation<T>(name, args)
        } catch (error: CancellationException) {
            throw error
        } catch (error: Exception) {
            notice = Notice(explain(error), refused = true)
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

/** What a failed call says to a person: an application refusal by its meaning, else its message and code. */
fun explain(error: Throwable): String =
    when (appCode(error)) {
        "LOCKED" -> "This page is locked."
        "FORBIDDEN" -> "You don’t have permission to do that."
        "NOT_FOUND" -> "This is no longer available."
        "ALREADY_MEMBER" -> "They’re already a member."
        "LAST_OWNER" -> "A space needs at least one owner."
        "HOME" -> "A space’s home page can’t be moved to Trash."
        "INVALID_TAG" -> "A tag is 1 to 32 characters."
        "UNAUTHENTICATED" -> "Sign in first."
        else -> when (codeOf(error)) {
            EmbeddedErrorCode.PENDING -> "This needs the deployment: it runs once you’re online."
            EmbeddedErrorCode.OFFLINE -> "You’re offline."
            else -> describe(error)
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
class SpaceModel(workspace: Workspace, val id: String) {
    val pages = workspace.client.pages<PageRow>(workspace.scope, "pages:list", mapOf("space" to id), 64.0) { it.id }.whole()
    val collapsed = mutableStateSetOf<String>()

    fun tree(entry: SpaceEntry): PageTree = PageTree(entry.space.pages, pages.results.associateBy { it.id }, collapsed)

    fun toggle(page: String) {
        if (!collapsed.remove(page)) collapsed.add(page)
    }

    fun reopen() = pages.reopen()

    fun close() = pages.close()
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

/** Why a revision was refused, in a person's words: the handler's code, else the typed one. */
fun Revision.reason(): String {
    val code = ((data as? JsonObject)?.get("code") as? JsonPrimitive)?.takeIf { it.isString }?.content
    return when (code) {
        "LOCKED" -> "the page was locked"
        "FORBIDDEN" -> "you no longer had permission"
        "MOVED" -> "another edit moved it first"
        "NOT_FOUND" -> "it was deleted"
        null -> this.code?.removePrefix("EMBEDDED_")?.lowercase()?.replace('_', ' ') ?: "the deployment refused it"
        else -> code.lowercase().replace('_', ' ')
    }
}
