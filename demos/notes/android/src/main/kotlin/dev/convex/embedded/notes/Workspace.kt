package dev.convex.embedded.notes

import java.util.concurrent.atomic.AtomicLong
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.merge
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.flatMapLatest
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonElement

sealed interface Route {
    data object Home : Route

    data class Space(val id: SpaceId) : Route

    data class Page(val id: PageId, val space: SpaceId) : Route

    data class History(val id: PageId, val space: SpaceId, val preview: RevisionId? = null) : Route

    data class Search(val model: SearchModel) : Route

    data class Trash(val model: TrashModel) : Route

    data object Devices : Route

    data object Locked : Route

    data class Join(val model: JoinModel) : Route
}

sealed interface WorkspaceOverlay {
    data object None : WorkspaceOverlay

    data class NewSpace(
        val name: String = "",
        val kind: SpaceKind = SpaceKind.Shared,
        val creating: Boolean = false,
    ) : WorkspaceOverlay

    data class ShareSpace(val space: SpaceId) : WorkspaceOverlay

    data class ConfirmDeleteSpace(val space: SpaceId, val name: String) : WorkspaceOverlay

    data object AddDevice : WorkspaceOverlay

    data class ApproveDevice(val request: String) : WorkspaceOverlay

    /** Why sync stopped, read from `sync` while it says so. */
    data object SyncStopped : WorkspaceOverlay
}

data class Notice(
    val message: String,
    val action: Action? = null,
    val lasting: Boolean = false,
    val id: Long = IDS.incrementAndGet(),
) {
    data class Action(val label: String, val run: () -> Unit)

    companion object {
        val IDS = AtomicLong(0L)
    }
}

/** An opened page's write the deployment refused, while it needs you (`PageModel.refusal`). */
data class Refusal(
    val page: PageId,
    val space: SpaceId,
    val title: String,
    val revision: Revision,
)

class Workspace(
    val services: AppServices,
    val scope: CoroutineScope,
    val sync: StateFlow<SyncState>,
    val user: UserId,
    val name: String,
    val onSignOut: () -> Unit,
) {
    val client = services.client

    /**
     * Held for the workspace's life, as the web, React Native and terminal apps hold it: it puts the
     * caller's `people` row on the device, so every handler naming the caller (`caller()`) runs
     * here, online and offline (docs/spec/sync/pages.yaml, Unreturned).
     */
    val me = client.live<Person?>(scope, "people:me")
    /** The caller's spaces, a page at a time (`spaces:list`). */
    val spaces = client.pages<SpaceEntry>(scope, "spaces:list", numItems = SpaceModel.BATCH) { it.space.id.raw }
    val pins = client.pages<PageRow>(scope, "local/pins:pinned", numItems = 64.0) { it.id.raw }
    val recent = client.pages<Visit>(scope, "local/recent:list", numItems = 8.0) { it.page.id.raw }
    val keys = client.live<KeysState>(scope, "_embedded/keys:state")
    val devices = client.live<List<DeviceRow>>(scope, "_embedded/keys:devices")

    private val _stack = MutableStateFlow<List<Route>>(emptyList())
    val stack: StateFlow<List<Route>> = _stack.asStateFlow()

    val route: StateFlow<Route> = _stack
        .map { it.lastOrNull() ?: Route.Home }
        .stateIn(scope, SharingStarted.Eagerly, Route.Home)

    val pinned: StateFlow<Set<PageId>> = pins.state
        .map { state -> state.items.mapTo(HashSet()) { it.id } }
        .stateIn(scope, SharingStarted.Eagerly, emptySet())

    private val _overlay = MutableStateFlow<WorkspaceOverlay>(WorkspaceOverlay.None)
    val overlay: StateFlow<WorkspaceOverlay> = _overlay.asStateFlow()

    private val _notice = MutableStateFlow<Notice?>(null)
    val notice: StateFlow<Notice?> = _notice.asStateFlow()

    private val models = HashMap<SpaceId, SpaceModel>()
    private val opened = MutableStateFlow<Map<PageId, PageModel>>(emptyMap())

    @OptIn(ExperimentalCoroutinesApi::class)
    val refusal: StateFlow<Refusal?> = opened
        .flatMapLatest { pages ->
            if (pages.isEmpty()) flowOf(null)
            else combine(pages.values.map { page ->
                page.refusal.map { revision ->
                    revision?.let { Refusal(page.id, page.space, page.title.draft.ifEmpty { "Untitled" }, it) }
                }
            }) { refusals -> refusals.firstNotNullOfOrNull { it } }
        }
        .stateIn(scope, SharingStarted.Eagerly, null)
    private val joins = HashMap<String, JoinModel>()
    init {
        scope.launch { keys.state.collect { syncNfc() } }
        scope.launch {
            // The first answer is where the device stands; a later unlocked one follows a locked one.
            keys.state.map { it.valueOrNull?.locked }.filterNotNull().distinctUntilChanged().drop(1)
                .filter { !it }
                .collect { showNotice(Notice("Added. Your sealed spaces are arriving.")) }
        }
        scope.launch {
            route.collect { syncNfc() }
        }
    }

    private fun syncNfc() {
        val currentKeys = keys.value
        services.nfcRequest.value = if (route.value == Route.Locked) currentKeys?.request else null
    }

    val isLocked: Boolean
        get() = keys.value?.locked == true

    fun showNotice(next: Notice?) {
        _notice.value = next
    }

    fun dismissNotice(id: Long) {
        if (_notice.value?.id == id) _notice.value = null
    }

    fun openOverlay(next: WorkspaceOverlay) {
        _overlay.value = next
    }

    fun closeOverlay() {
        _overlay.value = WorkspaceOverlay.None
    }

    fun updateNewSpace(name: String? = null, kind: SpaceKind? = null) {
        val current = _overlay.value
        if (current !is WorkspaceOverlay.NewSpace || current.creating) return
        _overlay.value = current.copy(
            name = name ?: current.name,
            kind = kind ?: current.kind,
        )
    }

    fun submitNewSpace() {
        val current = _overlay.value
        if (current !is WorkspaceOverlay.NewSpace || current.creating || keys.value?.locked != false) return
        val trimmed = current.name.trim()
        if (trimmed.isEmpty()) return
        _overlay.value = current.copy(creating = true)
        scope.launch {
            val created = createSpace(current.kind == SpaceKind.Private, trimmed)
            _overlay.value = WorkspaceOverlay.None
            if (created != null) go(Route.Space(created))
        }
    }

    fun requestApproval(request: String) {
        _overlay.value = WorkspaceOverlay.ApproveDevice(request)
    }

    fun entry(space: SpaceId): SpaceEntry? =
        spaces.results.firstOrNull { it.space.id == space } ?: space(space).heldEntry()

    fun space(id: SpaceId): SpaceModel = models.getOrPut(id) { SpaceModel(this, id) }

    fun name(entry: SpaceEntry): String =
        entry.name?.shown.orEmpty()

    fun page(id: PageId, space: SpaceId): PageModel? =
        opened.value[id] ?: entry(space)?.let { found ->
            PageModel(this, id, space, found.space.isPrivate).also { model -> opened.update { it + (id to model) } }
        }

    fun openSearch() {
        val current = route.value
        if (current is Route.Search) return
        go(Route.Search(SearchModel(this)))
    }

    fun openTrash(replace: Boolean = false) {
        val current = route.value
        if (current is Route.Trash) return
        go(Route.Trash(TrashModel(this)), replace = replace)
    }

    fun openJoin(text: String) {
        val model = joins.getOrPut(text) { JoinModel(this, text) }
        go(Route.Join(model))
    }

    fun go(next: Route, replace: Boolean = false) {
        if (next is Route.Page) {
            scope.launch {
                call<JsonElement>(
                    "local/recent:visit",
                    mapOf("page" to next.id.raw, "at" to System.currentTimeMillis().toDouble()),
                )
            }
        }
        if (next is Route.Space) space(next.id)
        _stack.update { current ->
            val base = if (replace) {
                current.forEach { closeRouteIfOrphaned(it, emptyList()) }
                emptyList()
            } else {
                current
            }
            if (base.lastOrNull() == next) base else base + next
        }
    }

    fun home() {
        val old = _stack.value
        _stack.value = emptyList()
        old.forEach { closeRouteIfOrphaned(it, emptyList()) }
    }

    fun back() {
        val current = _stack.value
        if (current.isEmpty()) return
        val left = current.last()
        val remaining = current.dropLast(1)
        _stack.value = remaining
        closeRouteIfOrphaned(left, remaining)
    }

    fun updateHistoryPreview(page: PageId, space: SpaceId, preview: RevisionId?) {
        _stack.update { current ->
            val last = current.lastOrNull()
            if (last is Route.History && last.id == page) {
                current.dropLast(1) + last.copy(preview = preview)
            } else {
                current + Route.History(page, space, preview)
            }
        }
    }

    private fun closeRouteIfOrphaned(left: Route, remaining: List<Route>) {
        when (left) {
            is Route.Search -> if (remaining.none { it is Route.Search && it.model === left.model }) left.model.close()
            is Route.Trash -> if (remaining.none { it is Route.Trash && it.model === left.model }) left.model.close()
            is Route.Join -> if (remaining.none { it is Route.Join && it.model === left.model }) {
                joins.remove(left.model.text)?.close()
            }
            else -> Unit
        }
    }

    fun editableSpaceForQuickNote(): SpaceId? {
        val editableIds = spaces.results
            .filter { it.member.role.canEdit && !(it.space.isPrivate && isLocked) }
            .map { it.space.id }
        if (editableIds.isEmpty()) return null
        val editableSet = editableIds.toHashSet()
        val recentSpace = recent.results
            .firstOrNull { it.page.trashedAt == null && it.page.space in editableSet }
            ?.page
            ?.space
        return recentSpace ?: editableIds.first()
    }

    suspend fun createQuickNote() {
        val target = editableSpaceForQuickNote()
        if (target == null) {
            openOverlay(WorkspaceOverlay.NewSpace())
            return
        }
        createPage(target, parent = null, replace = false)
    }

    suspend fun createPage(space: SpaceId, parent: PageId?, replace: Boolean) {
        val id = call<PageId>(
            "pages:create",
            mapOf(
                "space" to space.raw,
                "parent" to parent?.raw,
                "after" to null,
                "title" to "",
            ),
        ) ?: return
        go(Route.Page(id, space), replace)
    }

    suspend fun createSpace(isPrivate: Boolean, title: String): SpaceId? =
        call<SpaceId>(
            "spaces:create",
            mapOf(
                "kind" to if (isPrivate) "private" else "shared",
                "name" to title,
            ),
        )

    suspend fun deleteSpace(space: SpaceId) {
        _overlay.value = WorkspaceOverlay.None
        if (run("spaces:remove", mapOf("id" to space.raw))) {
            _stack.update { current ->
                current.filterNot {
                    (it is Route.Space && it.id == space) ||
                        (it is Route.Page && it.space == space) ||
                        (it is Route.History && it.space == space)
                }
            }
            opened.update { pages ->
                pages.filterValues { model ->
                    if (model.space == space) scope.launch { model.close() }
                    model.space != space
                }
            }
            models.remove(space)?.close()
            showNotice(Notice("Space deleted"))
        }
    }

    suspend fun pin(page: PageId) {
        call<Boolean>("local/pins:toggle", mapOf("page" to page.raw))
    }

    suspend fun trashPage(page: PageId) {
        if (run("pages:trash", mapOf("id" to page.raw))) {
            _stack.update { current ->
                current.filterNot { (it is Route.Page && it.id == page) || (it is Route.History && it.id == page) }
            }
            showNotice(Notice("Moved to Trash"))
        }
    }

    suspend fun restore(page: PageId) = run("pages:restore", mapOf("id" to page.raw))

    suspend fun purge(page: PageId) = run("pages:purge", mapOf("id" to page.raw))

    suspend fun move(row: TreeRow, step: TreeRow.Step) {
        val (parent, after) = row.moved(step) ?: return
        run("pages:move", mapOf("id" to row.page.raw, "parent" to parent?.raw, "after" to after?.raw))
    }

    suspend fun unlock(value: String): Boolean =
        run("_embedded/keys:unlock", mapOf("value" to value.trim()), ::unlocking)

    /** [unlock] for a screen over the shell, whose notice would draw behind it: answers the refusal. */
    suspend fun unlocked(value: String): Failure? =
        attempt("_embedded/keys:unlock", mapOf("value" to value.trim()), ::unlocking)

    suspend fun removeDevice(device: DeviceKey) =
        run("_embedded/keys:remove", mapOf("device" to device.raw))

    suspend fun invite(space: SpaceId, role: MemberRole): String {
        val invite = client.mutation<Invite>(
            "_embedded/keys:invite",
            mapOf("audience" to space.raw, "url" to "${BuildConfig.LINK_ORIGIN}/join"),
        )
        client.mutation(
            "invites:create",
            mapOf("space" to space.raw, "token" to invite.token.raw, "role" to role.wire),
        )
        return invite.link
    }

    fun reopen() {
        spaces.reopen()
        pins.reopen()
        recent.reopen()
        keys.reopen()
        devices.reopen()
        models.values.forEach { it.reopen() }
        opened.value.values.forEach { it.reopen() }
        joins.values.forEach { it.reopen() }
        _stack.value.forEach { route ->
            when (route) {
                is Route.Search -> route.model.reopen()
                is Route.Trash -> route.model.reopen()
                else -> Unit
            }
        }
    }

    suspend fun close() {
        services.nfcRequest.value = null
        for (page in opened.value.values) page.close()
        opened.value = emptyMap()
        me.close()
        spaces.close()
        pins.close()
        recent.close()
        keys.close()
        devices.close()
        models.values.forEach { it.close() }
        models.clear()
        joins.values.forEach { it.close() }
        joins.clear()
        _stack.value.forEach { route ->
            when (route) {
                is Route.Search -> route.model.close()
                is Route.Trash -> route.model.close()
                else -> Unit
            }
        }
    }

    /** Runs the mutation `name`, whatever it returns: Convex's void `mutation` reads only a null answer. */
    suspend fun run(name: String, args: Map<String, Any?>, refusal: (Throwable) -> Failure = ::explain): Boolean =
        attempt(name, args, refusal)?.let { showNotice(Notice(it.told)); false } ?: true

    /** Runs the mutation `name` as [run] does, answering its failure instead of showing it, null once it succeeds. */
    suspend fun attempt(name: String, args: Map<String, Any?>, refusal: (Throwable) -> Failure = ::explain): Failure? =
        try {
            client.mutation<JsonElement>(name, args)
            null
        } catch (error: CancellationException) {
            throw error
        } catch (error: Exception) {
            refusal(error)
        }

    suspend inline fun <reified T> call(name: String, args: Map<String, Any?>): T? =
        try {
            client.mutation<T>(name, args)
        } catch (error: CancellationException) {
            throw error
        } catch (error: Exception) {
            showNotice(Notice(explain(error).told))
            null
        }
}

class SpaceModel(private val workspace: Workspace, val id: SpaceId) {
    private var listed: Pages<PageRow>? = null
    private val levels = HashMap<PageId?, Pages<PageRow>>()
    private val watches = ArrayList<Job>()

    /** The space's pages outside Trash, the last edited first (`pages:list`), held from the first read. */
    val pages: Pages<PageRow>
        get() = listed ?: workspace.client.pages<PageRow>(
            workspace.scope,
            "pages:list",
            mapOf("space" to id.raw),
            numItems = BATCH,
        ) { it.id.raw }.also { listed = it }

    private var got: Live<SpaceEntry>? = null

    private val _expanded = MutableStateFlow<Set<PageId>>(emptySet())

    private val _tree = MutableStateFlow<List<TreeLine>>(emptyList())

    /** The tree as the screen shows it: the top level, and under each expanded page its level. */
    val tree: StateFlow<List<TreeLine>> = _tree.asStateFlow()

    /** One level of the tree (`pages:children`), the top level when [parent] is null, held from the first read. */
    fun level(parent: PageId?): Pages<PageRow> =
        levels.getOrPut(parent) {
            workspace.client.pages<PageRow>(
                workspace.scope,
                "pages:children",
                mapOf("space" to id.raw, "parent" to parent?.raw),
                numItems = BATCH,
            ) { it.id.raw }.also { level ->
                watches.add(workspace.scope.launch { level.state.collect { lay() } })
            }
        }

    fun expanded(page: PageId): Boolean = page in _expanded.value

    fun toggle(page: PageId) {
        _expanded.update { current -> if (page in current) current - page else current + page }
        lay()
    }

    fun expand(page: PageId) {
        _expanded.update { it + page }
        lay()
    }

    /** The row of [page] among the pages the list or the tree loaded, null where none did. */
    fun row(page: PageId): PageRow? =
        listed?.results?.firstOrNull { it.id == page }
            ?: levels.values.firstNotNullOfOrNull { level -> level.results.firstOrNull { it.id == page } }

    private fun lay() {
        val lines = ArrayList<TreeLine>()
        lay(null, emptyList(), lines)
        _tree.value = lines
    }

    private fun lay(parent: PageId?, above: List<PageId>, into: MutableList<TreeLine>) {
        val level = level(parent)
        val results = level.results
        results.forEachIndexed { at, page ->
            into.add(
                TreeLine.Page(
                    TreeRow(
                        row = page,
                        above = above,
                        earlier = results.getOrNull(at - 2)?.id,
                        previous = results.getOrNull(at - 1)?.id,
                        next = results.getOrNull(at + 1)?.id,
                    ),
                ),
            )
            if (page.id in _expanded.value) lay(page.id, above + page.id, into)
        }
        val state = level.current
        if (state is PagesState.Loaded && state.tail !is PagesState.Tail.Exhausted) {
            into.add(TreeLine.More(parent, above.size, state.pages, state.tail))
        }
    }

    fun heldFlow(): StateFlow<QueryState<SpaceEntry>> {
        val live = got ?: workspace.client.live<SpaceEntry>(
            workspace.scope,
            "spaces:get",
            mapOf("id" to id.raw),
        ).also { got = it }
        return live.state
    }

    fun heldEntry(): SpaceEntry? = heldFlow().value.valueOrNull

    fun reopen() {
        listed?.reopen()
        levels.values.forEach { it.reopen() }
        got?.reopen()
    }

    fun close() {
        watches.forEach { it.cancel() }
        listed?.close()
        levels.values.forEach { it.close() }
        got?.close()
    }

    companion object {
        /** How many pages of a list or a level of the tree the space asks for at a time. */
        const val BATCH = 50.0
    }
}

/** Whether `pages` has a page not read yet. */
private fun unread(pages: Pages<*>): Boolean = (pages.current as? PagesState.Loaded)?.tail is PagesState.Tail.CanLoadMore

/** The pages several reads have answered together, which moves with each, an empty one too. */
private fun answered(reads: List<Pages<*>>): Int = reads.sumOf { (it.current as? PagesState.Loaded)?.pages ?: 0 }

/**
 * Where several reads end together: loading while one loads, its first page too, else more while
 * one has more, so no read still loading lets the list say it is empty.
 */
private fun tail(reads: List<Pages<*>>): PagesState.Tail {
    val tails = reads.map {
        when (val state = it.current) {
            PagesState.LoadingFirst -> PagesState.Tail.LoadingMore
            is PagesState.FailedFirst -> PagesState.Tail.FailedMore(state.failure, state.code)
            is PagesState.Loaded -> state.tail
        }
    }
    return tails.firstOrNull { it == PagesState.Tail.LoadingMore }
        ?: tails.firstOrNull { it == PagesState.Tail.CanLoadMore }
        ?: tails.firstOrNull { it is PagesState.Tail.FailedMore }
        ?: PagesState.Tail.Exhausted
}

class SearchModel(private val workspace: Workspace) {
    data class PageMatch(val page: PageRow, val space: SpaceId)

    data class TextMatch(val hit: Hit, val snippet: Snippet, val title: String, val space: SpaceId)

    sealed interface Phase {
        data object Blank : Phase

        data object Asked : Phase

        /** `read` and `tail`: the pages of spaces and matches answered, and what the list reads at its end. */
        data class Done(
            val query: String,
            val pages: List<PageMatch>,
            val texts: List<TextMatch>,
            val read: Int,
            val tail: PagesState.Tail,
        ) : Phase
    }

    private val _query = MutableStateFlow("")
    val query: StateFlow<String> = _query.asStateFlow()

    private val _phase = MutableStateFlow<Phase>(Phase.Blank)
    val phase: StateFlow<Phase> = _phase.asStateFlow()

    /**
     * What one listed space contributes to the query: a shared space's title and text searches, or
     * a private space's own page list, whose sealed titles are matched on this device; each with the
     * watch that refreshes the results as it answers.
     */
    private sealed interface Held {
        val watch: Job

        class Shared(val titles: Pages<PageRow>, val bodies: Pages<Hit>, override val watch: Job) : Held

        class Private(val pages: Pages<PageRow>, override val watch: Job) : Held
    }

    /** Every listed space's reads for the query, by space, following the list as spaces arrive. */
    private var held: Map<SpaceId, Held> = emptyMap()

    private val watch = workspace.scope.launch {
        workspace.spaces.state.collect {
            follow()
            refresh()
        }
    }

    fun type(next: String) {
        if (next == _query.value) return
        _query.value = next
        clearQueries()
        follow()
        refresh()
    }

    /**
     * Opens the reads of each space the list newly names while a query is typed, and closes those of
     * spaces it dropped. A new read's watch starts once `held` names it, as `TrashModel` does.
     */
    private fun follow() {
        val words = _query.value.trim()
        if (words.isEmpty()) return
        val opened = ArrayList<Held>()
        val next = workspace.spaces.results.associate { entry ->
            entry.space.id to (held[entry.space.id] ?: open(entry, words).also(opened::add))
        }
        for ((id, gone) in held) if (id !in next) drop(gone)
        held = next
        opened.forEach { it.watch.start() }
    }

    private fun open(entry: SpaceEntry, words: String): Held {
        val space = entry.space.id
        if (entry.space.isPrivate) {
            val pages = workspace.space(space).pages
            return Held.Private(pages, workspace.scope.launch(start = CoroutineStart.LAZY) { pages.state.collect { refresh() } })
        }
        val args = mapOf("space" to space.raw, "query" to words)
        val titles = workspace.client.pages<PageRow>(workspace.scope, "pages:search", args, numItems = 16.0) { it.id.raw }
        val bodies = workspace.client.pages<Hit>(workspace.scope, "blocks:search", args, numItems = 16.0) { it.id.raw }
        val watch = workspace.scope.launch(start = CoroutineStart.LAZY) {
            merge(titles.state, bodies.state).collect { refresh() }
        }
        return Held.Shared(titles, bodies, watch)
    }

    /** Cancels a space's watch, and closes its searches; a private space's list is its model's. */
    private fun drop(gone: Held) {
        gone.watch.cancel()
        if (gone is Held.Shared) {
            gone.titles.close()
            gone.bodies.close()
        }
    }

    private fun refresh() {
        val currentQuery = _query.value
        val words = currentQuery.lowercase().split(Regex("\\s+")).filter { it.isNotEmpty() }
        if (words.isEmpty()) {
            _phase.value = Phase.Blank
            return
        }
        val reads = reads()
        if (workspace.spaces.current is PagesState.LoadingFirst || (reads.isNotEmpty() && reads.all { it.current is PagesState.LoadingFirst })) {
            _phase.value = Phase.Asked
            return
        }
        val pages = held.flatMap { (space, read) ->
            when (read) {
                is Held.Shared -> read.titles.results.filter { it.trashedAt == null }.map { PageMatch(it, space) }
                is Held.Private -> read.pages.results.filter { page ->
                    val shown = page.title.opened?.lowercase()?.split(Regex("\\s+"))
                    page.trashedAt == null && shown != null && words.all { word -> shown.any { it.startsWith(word) } }
                }.map { PageMatch(it, space) }
            }
        }
        val texts = held.flatMap { (space, read) ->
            if (read !is Held.Shared) return@flatMap emptyList()
            val model = workspace.space(space)
            read.bodies.results.map { hit ->
                TextMatch(
                    hit = hit,
                    snippet = Snippet.of(hit.text, currentQuery),
                    title = model.row(hit.page)?.name.orEmpty(),
                    space = space,
                )
            }
        }
        val all = listOf(workspace.spaces) + reads
        _phase.value = Phase.Done(currentQuery.trim(), pages, texts, answered(all), tail(all))
    }

    /** Every read the results come from: each shared space's matches, each private space's pages. */
    private fun reads(): List<Pages<*>> = held.values.flatMap { read ->
        when (read) {
            is Held.Shared -> listOf(read.titles, read.bodies)
            is Held.Private -> listOf(read.pages)
        }
    }

    /** Reads the next page of the caller's spaces and of every read that has one. */
    fun loadMore() {
        if (unread(workspace.spaces)) workspace.spaces.loadMore()
        reads().filter(::unread).forEach { it.loadMore() }
    }

    fun reopen() = held.values.filterIsInstance<Held.Shared>().forEach {
        it.titles.reopen()
        it.bodies.reopen()
    }

    private fun clearQueries() {
        held.values.forEach(::drop)
        held = emptyMap()
    }

    fun close() {
        watch.cancel()
        clearQueries()
    }
}

class TrashModel(private val workspace: Workspace) {
    data class Item(val entry: SpaceEntry, val page: PageRow)

    sealed interface Phase {
        data object Asked : Phase

        /** `read` and `tail`: the pages of spaces and trashed pages answered, and what the list reads at its end. */
        data class Ready(val items: List<Item>, val read: Int, val tail: PagesState.Tail) : Phase
    }

    private val _phase = MutableStateFlow<Phase>(Phase.Asked)
    val phase: StateFlow<Phase> = _phase.asStateFlow()

    private val _confirmPurge = MutableStateFlow<PageRow?>(null)
    val confirmPurge: StateFlow<PageRow?> = _confirmPurge.asStateFlow()

    /** One space's trashed pages, read while a loaded page of `spaces:list` holds the space. */
    private class Held(val entry: SpaceEntry, val pages: Pages<PageRow>, val watch: Job)

    /** Every listed space's read, by space, following the list as spaces arrive and leave. */
    private var held: Map<SpaceId, Held> = emptyMap()

    private val watch = workspace.scope.launch {
        workspace.spaces.state.collect {
            follow()
            refresh()
        }
    }

    /**
     * Opens a read for each space the list newly names, and closes the reads of spaces it dropped.
     * A new read's watch starts once `held` names it: a state flow hands its current value at once,
     * so a watch started before would refresh over the spaces held without it.
     */
    private fun follow() {
        val opened = ArrayList<Held>()
        val next = workspace.spaces.results.associate { entry ->
            val kept = held[entry.space.id]
            entry.space.id to if (kept == null) open(entry).also(opened::add) else Held(entry, kept.pages, kept.watch)
        }
        for ((id, gone) in held) {
            if (id in next) continue
            gone.watch.cancel()
            gone.pages.close()
        }
        held = next
        opened.forEach { it.watch.start() }
    }

    private fun open(entry: SpaceEntry): Held {
        val pages = workspace.client.pages<PageRow>(
            workspace.scope,
            "pages:trashed",
            mapOf("space" to entry.space.id.raw),
            numItems = 50.0,
        ) { it.id.raw }
        return Held(entry, pages, workspace.scope.launch(start = CoroutineStart.LAZY) { pages.state.collect { refresh() } })
    }

    private fun refresh() {
        if (workspace.spaces.current is PagesState.LoadingFirst || held.values.any { it.pages.current is PagesState.LoadingFirst }) {
            _phase.value = Phase.Asked
            return
        }
        val rows = held.values
            .flatMap { space -> space.pages.results.map { Item(space.entry, it) } }
            .sortedByDescending { it.page.trashedAt ?: 0.0 }
        val all = listOf(workspace.spaces) + held.values.map { it.pages }
        _phase.value = Phase.Ready(rows, answered(all), tail(all))
    }

    fun loadMore() {
        if (unread(workspace.spaces)) workspace.spaces.loadMore()
        held.values.filter { unread(it.pages) }.forEach { it.pages.loadMore() }
    }

    fun askPurge(page: PageRow) {
        _confirmPurge.value = page
    }

    fun cancelPurge() {
        _confirmPurge.value = null
    }

    fun reopen() = held.values.forEach { it.pages.reopen() }

    fun close() {
        watch.cancel()
        held.values.forEach {
            it.watch.cancel()
            it.pages.close()
        }
        held = emptyMap()
    }
}
