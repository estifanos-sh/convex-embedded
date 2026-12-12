package dev.convex.embedded.notes

import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.convex.android.EmbeddedErrorCode

/** One opened page: its row, title, body, tags and lock, revisions and comments. */
class PageModel(private val workspace: Workspace, val id: String, val space: String, val private: Boolean) {

    private val client = workspace.client
    private val scope = workspace.scope

    val entry = client.live<PageEntry?>(scope, "pages:get", mapOf("id" to id))

    /** When the page was last written and by whom, the later of its row's and its blocks' writes. */
    val edited = client.live<Edited?>(scope, "pages:edited", mapOf("id" to id))

    /**
     * The title as typed: a shared page's each keystroke the edit from what the field showed,
     * merged with every concurrent edit (`demos/notes/lib/title.ts`); a private page's sealed whole,
     * the head run deciding between two.
     */
    val title = Title(scope) { base, next ->
        if (private) {
            client.mutation("pages:sealTitle", mapOf("space" to space, "id" to id, "sealed" to next))
        } else {
            client.mutation("pages:editTitle", mapOf("id" to id, "title" to next) + (base?.let { mapOf("base" to it) } ?: emptyMap()))
        }
    }
    val body = Body(scope, client, id, space, private, title)

    /** The page's revisions, held while it is open so a refused write is told as it lands. */
    val revisions = client.live<PageResult<Revision>>(
        scope,
        "rev:list",
        mapOf("id" to id, "paginationOpts" to mapOf("numItems" to 64.0, "cursor" to null)),
    )
    var comments: Pages<CommentRow>? by mutableStateOf(null)
        private set
    var commenting by mutableStateOf(false)
    var sharing by mutableStateOf(false)

    /** The revision History shows, read only, until it is restored or History closes. */
    var preview by mutableStateOf<Revision?>(null)
    private var refused: Set<String>? = null

    init {
        entry.changed = {
            entry.value?.page?.let { title.read(it.name) }
            body.titled()
        }
        revisions.changed = { told() }
    }

    val row: PageRow?
        get() = entry.value?.page

    val meta: MetaRow?
        get() = entry.value?.meta

    // Each derived: `pages:get` answers anew on each keystroke of the title, and the screen reads
    // these to choose what it shows, so it is told only when one of them changes.
    private val lockedState = derivedStateOf { meta?.locked == true }
    private val loadedState = derivedStateOf { entry.value != null && body.loaded }
    private val sealedState = derivedStateOf { entry.code == EmbeddedErrorCode.UNHELD || body.readCode == EmbeddedErrorCode.UNHELD }
    private val forgedState = derivedStateOf { entry.code == EmbeddedErrorCode.SEALED || body.readCode == EmbeddedErrorCode.SEALED }
    private val unavailableState = derivedStateOf {
        when {
            sealed || forged -> null
            entry.state is Live.State.Ready && entry.value == null -> Failure.Said("This page is no longer available.")
            else -> entry.failure ?: body.readFailure
        }
    }
    private val iconState = derivedStateOf { row?.icon }

    val locked: Boolean
        get() = lockedState.value

    val loaded: Boolean
        get() = loadedState.value

    /** Whether the page's content waits on a key this device does not hold. */
    val sealed: Boolean
        get() = sealedState.value

    /** Whether a sealed value would not open under any key: forged or of the wrong shape. */
    val forged: Boolean
        get() = forgedState.value

    val unavailable: Failure?
        get() = unavailableState.value

    /** The page's icon, when it has one. */
    val icon: String?
        get() = iconState.value

    val saving: Boolean
        get() = title.saving || body.saving

    val failure: Failure?
        get() = title.failure ?: body.failure

    /** Tells each refused write of this page as it lands: the first answer is what was already there. */
    private fun told() {
        val page = revisions.value?.page ?: return
        val rejected = page.filter { it.origin == "rejected" }
        val ids = rejected.mapTo(HashSet()) { it.revId }
        val before = refused
        refused = ids
        if (before == null) return
        val fresh = rejected.firstOrNull { it.revId !in before } ?: return
        val named = title.draft.ifEmpty { "Untitled" }
        workspace.refusal = Refusal(id, space, named, fresh)
        workspace.notice = Notice("Your edit to $named wasn’t saved", action = "Review") { review(fresh) }
    }

    /** History, opened at [revision]. */
    fun review(revision: Revision) {
        preview = revision
        workspace.go(Route.History(id, space))
    }

    fun openComments() {
        if (comments == null) {
            comments = client.pages<CommentRow>(scope, "comments:list", mapOf("page" to id), 64.0) { it.id }.whole()
        }
        commenting = true
    }

    suspend fun tag(tag: String, present: Boolean) = workspace.run("pages:tag", mapOf("id" to id, "tag" to tag, "present" to present))

    suspend fun lock(locked: Boolean) = workspace.run("pages:lock", mapOf("id" to id, "locked" to locked))

    suspend fun icon(icon: String?) = workspace.run("pages:update", mapOf("id" to id, "icon" to icon))

    suspend fun savepoint() {
        settle()
        workspace.run("rev:create", mapOf("id" to id))
    }

    suspend fun restore(revision: Revision) {
        settle()
        if (workspace.run("rev:restore", mapOf("id" to id, "revId" to revision.revId))) {
            preview = null
            workspace.notice = Notice("Restored")
        }
    }

    /** A comment by the signed-in user: a private space's sealed by the call. */
    suspend fun comment(text: String) {
        val body = text.trim()
        if (body.isEmpty()) return
        val args = mapOf("space" to space, "page" to id)
        workspace.run("comments:create", if (private) args + mapOf("body" to "", "sealed" to body) else args + ("body" to body))
    }

    suspend fun react(comment: String) = workspace.run("comments:react", mapOf("id" to comment, "delta" to 1.0))

    suspend fun removeComment(comment: String) = workspace.run("comments:remove", mapOf("id" to comment))

    suspend fun settle() {
        title.settle()
        body.settle()
    }

    fun reopen() {
        entry.reopen()
        body.reopen()
        revisions.reopen()
        comments?.reopen()
    }

    suspend fun close() {
        settle()
        entry.close()
        body.close()
        revisions.close()
        comments?.close()
    }
}
