package dev.convex.embedded.notes

import java.util.concurrent.atomic.AtomicLong
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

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

    data class SyncStopped(
        val failure: dev.convex.android.ClientException.EmbeddedException,
        val unsent: Int,
    ) : WorkspaceOverlay
}

data class Notice(
    val message: String,
    val action: Action? = null,
    val lasting: Boolean = false,
    val id: Long = IDS.incrementAndGet(),
) {
    data class Action(val label: String, val run: () -> Unit)

    private companion object {
        val IDS = AtomicLong(0L)
    }
}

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

    val spaces = client.pages<SpaceEntry>(scope, "spaces:list", numItems = 32.0, loadAll = true) { it.space.id.raw }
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

    private val _refusal = MutableStateFlow<Refusal?>(null)
    val refusal: StateFlow<Refusal?> = _refusal.asStateFlow()

    private val models = HashMap<SpaceId, SpaceModel>()
    private val opened = HashMap<PageId, PageModel>()
    private val joins = HashMap<String, JoinModel>()
    private var wasLocked: Boolean? = null

    init {
        keys.changed = {
            val locked = keys.value?.locked
            if (wasLocked == true && locked == false) {
                showNotice(Notice("Added. Your sealed spaces are arriving."))
            }
            if (locked != null) wasLocked = locked
            syncNfc()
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

    fun reportRefusal(next: Refusal) {
        _refusal.value = next
        showNotice(
            Notice(
                message = "Your edit to ${next.title} wasn’t saved",
                action = Notice.Action("Review") { page(next.page, next.space)?.review(next.revision) },
            ),
        )
    }

    fun dismissRefusal() {
        _refusal.value = null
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
        if (current !is WorkspaceOverlay.NewSpace || current.creating) return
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
        entry.name?.shown ?: space(entry.space.id).sealedName().orEmpty()

    fun page(id: PageId, space: SpaceId): PageModel? =
        opened[id] ?: entry(space)?.let { found ->
            PageModel(this, id, space, found.space.isPrivate).also { opened[id] = it }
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
                quiet {
                    client.mutation(
                        "local/recent:visit",
                        mapOf("page" to next.id.raw, "at" to System.currentTimeMillis().toDouble()),
                    )
                }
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
        val tree = entry(space)?.let { space(space).tree(it) }
        val after = tree?.last(parent)
        val id = call<PageId>(
            "pages:create",
            mapOf(
                "space" to space.raw,
                "parent" to parent?.raw,
                "after" to after?.raw,
                "title" to "",
            ),
        ) ?: return
        go(Route.Page(id, space), replace)
    }

    suspend fun createSpace(isPrivate: Boolean, title: String): SpaceId? {
        val space = call<SpaceId>(
            "spaces:create",
            mapOf(
                "kind" to if (isPrivate) "private" else "shared",
                "name" to if (isPrivate) "" else title,
            ),
        ) ?: return null
        if (isPrivate && title.isNotEmpty()) {
            try {
                client.mutation("spaces:seal", mapOf("space" to space.raw, "sealed" to title))
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                showNotice(Notice("This space’s name wasn’t sealed. ${explain(error).told}", lasting = true))
            }
        }
        return space
    }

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
            opened.entries.removeAll { (_, model) ->
                if (model.space == space) {
                    scope.launch { model.close() }
                    true
                } else {
                    false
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

    suspend fun move(space: SpaceId, page: PageId, step: PageTree.Step) {
        val entry = entry(space) ?: return
        val (parent, after) = space(space).tree(entry).moved(page, step) ?: return
        run("pages:move", mapOf("id" to page.raw, "parent" to parent?.raw, "after" to after?.raw))
    }

    suspend fun unlock(value: String): Boolean =
        run("_embedded/keys:unlock", mapOf("value" to value.trim()))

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
        opened.values.forEach { it.reopen() }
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
        for (page in opened.values) page.close()
        opened.clear()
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

    suspend fun run(name: String, args: Map<String, Any?>): Boolean =
        try {
            client.mutation(name, args)
            true
        } catch (error: CancellationException) {
            throw error
        } catch (error: Exception) {
            showNotice(Notice(explain(error).told))
            false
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

    private suspend fun quiet(block: suspend () -> Unit) {
        try {
            block()
        } catch (error: CancellationException) {
            throw error
        } catch (_: Exception) {
        }
    }
}

class SpaceModel(private val workspace: Workspace, val id: SpaceId) {
    val pages = workspace.client.pages<PageRow>(
        workspace.scope,
        "pages:list",
        mapOf("space" to id.raw),
        numItems = 64.0,
        loadAll = true,
    ) { it.id.raw }

    private var named: Live<NameRow?>? = null
    private var got: Live<SpaceEntry>? = null

    private val _collapsed = MutableStateFlow<Set<PageId>>(emptySet())
    val collapsed: StateFlow<Set<PageId>> = _collapsed.asStateFlow()

    fun tree(entry: SpaceEntry, collapsedIds: Set<PageId> = _collapsed.value): PageTree =
        PageTree(entry.space.pages, pages.results.associateBy { it.id }, collapsedIds)

    fun toggleCollapse(page: PageId) {
        _collapsed.update { current -> if (page in current) current - page else current + page }
    }

    fun expand(page: PageId) {
        _collapsed.update { it - page }
    }

    fun sealedNameFlow(): StateFlow<QueryState<NameRow?>> {
        val live = named ?: workspace.client.live<NameRow?>(
            workspace.scope,
            "spaces:name",
            mapOf("id" to id.raw),
        ).also { named = it }
        return live.state
    }

    fun sealedName(): String? = sealedNameFlow().value.valueOrNull?.shown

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

class SearchModel(private val workspace: Workspace) {
    data class PageMatch(val page: PageRow, val space: SpaceId)

    data class TextMatch(val hit: Hit, val snippet: Snippet, val title: String, val space: SpaceId)

    sealed interface Phase {
        data object Blank : Phase

        data object Asked : Phase

        data class Done(val query: String, val pages: List<PageMatch>, val texts: List<TextMatch>) : Phase
    }

    private val _query = MutableStateFlow("")
    val query: StateFlow<String> = _query.asStateFlow()

    private val _phase = MutableStateFlow<Phase>(Phase.Blank)
    val phase: StateFlow<Phase> = _phase.asStateFlow()

    private var titles: List<Pair<SpaceId, Pages<PageRow>>> = emptyList()
    private var bodies: List<Pair<SpaceId, Pages<Hit>>> = emptyList()

    fun type(next: String) {
        if (next == _query.value) return
        _query.value = next
        clearQueries()
        val words = next.trim()
        if (words.isEmpty()) {
            _phase.value = Phase.Blank
            return
        }
        val shared = workspace.spaces.results.filter { !it.space.isPrivate }.map { it.space.id }
        titles = shared.map { space ->
            space to workspace.client.pages<PageRow>(
                workspace.scope,
                "pages:search",
                mapOf("space" to space.raw, "query" to words),
                numItems = 16.0,
            ) { it.id.raw }.also { it.changed = { refresh() } }
        }
        bodies = shared.map { space ->
            space to workspace.client.pages<Hit>(
                workspace.scope,
                "blocks:search",
                mapOf("space" to space.raw, "query" to words),
                numItems = 16.0,
            ) { it.id.raw }.also { it.changed = { refresh() } }
        }
        refresh()
    }

    private fun refresh() {
        val currentQuery = _query.value
        val words = currentQuery.lowercase().split(Regex("\\s+")).filter { it.isNotEmpty() }
        if (words.isEmpty()) {
            _phase.value = Phase.Blank
            return
        }
        val allQueries = titles.map { it.second } + bodies.map { it.second }
        if (allQueries.isNotEmpty() && allQueries.all { it.current is PagesState.LoadingFirst }) {
            _phase.value = Phase.Asked
            return
        }
        val sharedPages = titles.flatMap { (space, found) ->
            found.results.filter { it.trashedAt == null }.map { PageMatch(it, space) }
        }
        val privatePages = workspace.spaces.results.filter { it.space.isPrivate }.flatMap { entry ->
            workspace.space(entry.space.id).pages.results.filter { page ->
                val held = page.name.lowercase().split(Regex("\\s+"))
                page.trashedAt == null && words.all { word -> held.any { it.startsWith(word) } }
            }.map { PageMatch(it, entry.space.id) }
        }
        val textHits = bodies.flatMap { (space, found) ->
            val spacePages = workspace.space(space).pages.results.associateBy { it.id }
            found.results.map { hit ->
                TextMatch(
                    hit = hit,
                    snippet = Snippet.of(hit.text, currentQuery),
                    title = spacePages[hit.page]?.name.orEmpty(),
                    space = space,
                )
            }
        }
        _phase.value = Phase.Done(currentQuery.trim(), sharedPages + privatePages, textHits)
    }

    fun reopen() = (titles.map { it.second } + bodies.map { it.second }).forEach { it.reopen() }

    private fun clearQueries() {
        (titles.map { it.second } + bodies.map { it.second }).forEach { it.close() }
        titles = emptyList()
        bodies = emptyList()
    }

    fun close() {
        clearQueries()
    }
}

class TrashModel(private val workspace: Workspace) {
    data class Item(val entry: SpaceEntry, val page: PageRow)

    sealed interface Phase {
        data object Asked : Phase

        data class Ready(val items: List<Item>) : Phase
    }

    private val _phase = MutableStateFlow<Phase>(Phase.Asked)
    val phase: StateFlow<Phase> = _phase.asStateFlow()

    private val _confirmPurge = MutableStateFlow<PageRow?>(null)
    val confirmPurge: StateFlow<PageRow?> = _confirmPurge.asStateFlow()

    private val spaceQueries = workspace.spaces.results.map { entry ->
        entry to workspace.client.pages<PageRow>(
            workspace.scope,
            "pages:trashed",
            mapOf("space" to entry.space.id.raw),
            numItems = 64.0,
            loadAll = true,
        ) { it.id.raw }.also { it.changed = { refresh() } }
    }

    init {
        refresh()
    }

    private fun refresh() {
        if (workspace.spaces.current is PagesState.LoadingFirst || spaceQueries.any { it.second.current is PagesState.LoadingFirst }) {
            _phase.value = Phase.Asked
            return
        }
        val rows = spaceQueries
            .flatMap { (entry, pages) -> pages.results.map { Item(entry, it) } }
            .sortedByDescending { it.page.trashedAt ?: 0.0 }
        _phase.value = Phase.Ready(rows)
    }

    fun askPurge(page: PageRow) {
        _confirmPurge.value = page
    }

    fun cancelPurge() {
        _confirmPurge.value = null
    }

    fun reopen() = spaceQueries.forEach { it.second.reopen() }

    fun close() = spaceQueries.forEach { it.second.close() }
}
