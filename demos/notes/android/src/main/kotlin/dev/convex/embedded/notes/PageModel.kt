package dev.convex.embedded.notes

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.text.input.InputTransformation
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.ui.text.TextRange
import dev.convex.android.EmbeddedErrorCode
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.launch

enum class SealedKind {
    LockedDevice,
    WaitingForKey,
    Forged,
}

sealed interface PagePhase {
    data object Asked : PagePhase

    data class Sealed(val kind: SealedKind) : PagePhase

    data class Unavailable(val failure: Failure) : PagePhase

    /**
     * What the screen shows of the page row, never the row: a title keystroke answers `pages:get`
     * anew with a new title and `updatedAt`, and an equal `Ready` emits nothing, so the keystroke
     * recomposes the title field alone.
     */
    data class Ready(
        val icon: String?,
        val tags: List<String>,
        val locked: Boolean,
    ) : PagePhase
}

sealed interface PageOverlay {
    data object None : PageOverlay

    data class Comments(val list: Pages<CommentRow>, val draft: String = "") : PageOverlay

    data object Share : PageOverlay

    data object IconPicker : PageOverlay

    data class Tags(val draft: String = "") : PageOverlay

    data object ConfirmTrash : PageOverlay
}

class PageModel(
    private val workspace: Workspace,
    val id: PageId,
    val space: SpaceId,
    val isPrivate: Boolean,
) {
    private val client = workspace.client
    private val scope = workspace.scope

    val entry = client.live<PageEntry?>(scope, "pages:get", mapOf("id" to id.raw))
    val edited = client.live<Edited?>(scope, "pages:edited", mapOf("id" to id.raw))

    val titleField = TextFieldState()
    private var titleInitialized = false

    val title = Title(scope) { base, next ->
        client.mutation(
            "pages:editTitle",
            mapOf("space" to space.raw, "id" to id.raw, "title" to next) + (base?.let { mapOf("base" to it) } ?: emptyMap()),
        )
    }

    val body = Body(scope, client, id, space) { tail ->
        mergeIntoTitle(tail)
    }

    val titleInput = InputTransformation {
        val typed = asCharSequence()
        val newline = typed.indexOf('\n')
        if (newline >= 0) {
            val raw = typed.toString()
            val head = raw.substring(0, newline)
            val tail = raw.substring(newline + 1).replace('\n', ' ')
            replace(0, length, head)
            selection = TextRange(head.length)
            title.type(head)
            body.splitFromTitle(tail)
            return@InputTransformation
        }
        val next = typed.toString()
        if (next == originalText.toString()) return@InputTransformation
        title.type(next)
    }

    val revisions = client.live<PageResult<Revision>>(
        scope,
        "rev:list",
        mapOf("id" to id.raw, "paginationOpts" to mapOf("numItems" to 64.0, "cursor" to null)),
    )

    private val _phase = MutableStateFlow<PagePhase>(PagePhase.Asked)
    val phase: StateFlow<PagePhase> = _phase.asStateFlow()

    private val _overlay = MutableStateFlow<PageOverlay>(PageOverlay.None)
    val overlay: StateFlow<PageOverlay> = _overlay.asStateFlow()

    private val _failure = MutableStateFlow<Failure?>(null)
    val failure: StateFlow<Failure?> = _failure.asStateFlow()

    private var commentsQuery: Pages<CommentRow>? = null
    private var seenRefused: Set<RevisionId>? = null

    init {
        entry.changed = { syncTitleFromEntry() }
        revisions.changed = { checkRefusals() }
        scope.launch {
            combine(entry.state, body.phase, workspace.keys.state) { entryState, bodyPhase, keysState ->
                val deviceLocked = keysState.valueOrNull?.locked == true
                val entryCode = entryState.codeOrNull
                val bodyCode = when (bodyPhase) {
                    is BodyPhase.Failed -> bodyPhase.code
                    else -> null
                }
                when {
                    entryCode == EmbeddedErrorCode.SEALED || bodyCode == EmbeddedErrorCode.SEALED ->
                        PagePhase.Sealed(SealedKind.Forged)
                    entryState is QueryState.Ready && entryState.value?.page?.title?.opened == null && entryState.value != null ->
                        PagePhase.Sealed(if (deviceLocked) SealedKind.LockedDevice else SealedKind.WaitingForKey)
                    entryState is QueryState.Ready && entryState.value == null ->
                        PagePhase.Unavailable(Failure.Said("This page is no longer available."))
                    entryState is QueryState.Failed ->
                        PagePhase.Unavailable(entryState.failure)
                    bodyPhase is BodyPhase.Failed ->
                        PagePhase.Unavailable(bodyPhase.failure)
                    entryState is QueryState.Ready && entryState.value != null && bodyPhase is BodyPhase.Ready ->
                        PagePhase.Ready(
                            icon = entryState.value.page.icon,
                            tags = entryState.value.meta?.tags.orEmpty(),
                            locked = entryState.value.meta?.locked == true,
                        )
                    else -> PagePhase.Asked
                }
            }.collect { _phase.value = it }
        }
        scope.launch {
            combine(title.failure, body.failure) { titleErr, bodyErr ->
                titleErr ?: bodyErr
            }.collect { _failure.value = it }
        }
    }

    @OptIn(ExperimentalFoundationApi::class)
    private fun syncTitleFromEntry() {
        val next = entry.value?.page?.title?.opened ?: return
        if (titleField.text.toString() != title.draft) return
        title.read(next)
        if (title.saving) return
        val first = !titleInitialized
        titleInitialized = true
        val was = titleField.text.toString()
        if (was != next) {
            titleField.edit {
                var prefix = 0
                while (prefix < was.length && prefix < next.length && was[prefix] == next[prefix]) prefix++
                var suffix = 0
                while (
                    suffix + prefix < was.length &&
                    suffix + prefix < next.length &&
                    was[was.length - 1 - suffix] == next[next.length - 1 - suffix]
                ) {
                    suffix++
                }
                val map = { at: Int ->
                    when {
                        at <= prefix -> at
                        at >= was.length - suffix -> at + next.length - was.length
                        else -> next.length - suffix
                    }
                }
                val kept = selection
                replace(prefix, was.length - suffix, next.substring(prefix, next.length - suffix))
                selection = TextRange(map(kept.start), map(kept.end))
            }
        }
        if (first) titleField.undoState.clearHistory()
    }

    private fun mergeIntoTitle(tail: String): Int {
        val current = titleField.text.toString()
        if (tail.isEmpty()) return current.length
        val combined = current + tail
        titleField.edit {
            replace(0, length, combined)
            selection = TextRange(current.length)
        }
        title.type(combined)
        return current.length
    }

    fun typeTitle(next: String, cursor: Int) {
        val newline = next.indexOf('\n')
        if (newline >= 0) {
            val head = next.substring(0, newline)
            val tail = next.substring(newline + 1)
            titleField.edit {
                replace(0, length, head)
                selection = TextRange(head.length)
            }
            title.type(head)
            body.splitFromTitle(tail)
        } else {
            titleField.edit {
                replace(0, length, next)
                selection = TextRange(cursor.coerceIn(0, next.length))
            }
            title.type(next)
        }
    }

    private fun checkRefusals() {
        val page = revisions.value?.page ?: return
        val rejected = page.filter { it.origin == "rejected" }
        val ids = rejected.mapTo(HashSet()) { it.revId }
        val before = seenRefused
        seenRefused = ids
        if (before == null) return
        val fresh = rejected.firstOrNull { it.revId !in before } ?: return
        val named = title.draft.ifEmpty { "Untitled" }
        workspace.reportRefusal(Refusal(id, space, named, fresh))
    }

    fun review(revision: Revision) {
        workspace.go(Route.History(id, space, revision.revId))
    }

    fun openComments() {
        val list = commentsQuery ?: client.pages<CommentRow>(
            scope,
            "comments:list",
            mapOf("page" to id.raw),
            numItems = 64.0,
            loadAll = true,
        ) { it.id.raw }.also { commentsQuery = it }
        _overlay.value = PageOverlay.Comments(list)
    }

    fun openOverlay(next: PageOverlay) {
        _overlay.value = next
    }

    fun closeOverlay() {
        _overlay.value = PageOverlay.None
    }

    fun updateCommentDraft(draft: String) {
        val current = _overlay.value
        if (current is PageOverlay.Comments) _overlay.value = current.copy(draft = draft)
    }

    fun updateTagDraft(draft: String) {
        val current = _overlay.value
        if (current is PageOverlay.Tags) _overlay.value = current.copy(draft = draft)
    }

    suspend fun submitComment() {
        val current = _overlay.value as? PageOverlay.Comments ?: return
        val text = current.draft.trim()
        if (text.isEmpty()) return
        _overlay.value = current.copy(draft = "")
        workspace.run("comments:create", mapOf("space" to space.raw, "page" to id.raw, "body" to text))
    }

    suspend fun submitTag() {
        val current = _overlay.value as? PageOverlay.Tags ?: return
        val trimmed = current.draft.trim()
        _overlay.value = current.copy(draft = "")
        if (trimmed.isNotEmpty()) tag(trimmed, true)
    }

    suspend fun tag(tag: String, present: Boolean) =
        workspace.run("pages:tag", mapOf("id" to id.raw, "tag" to tag, "present" to present))

    suspend fun lock(locked: Boolean) =
        workspace.run("pages:lock", mapOf("id" to id.raw, "locked" to locked))

    suspend fun setIcon(icon: String?) {
        _overlay.value = PageOverlay.None
        workspace.run("pages:update", mapOf("id" to id.raw, "icon" to icon))
    }

    suspend fun savepoint() {
        settle()
        if (workspace.run("rev:create", mapOf("id" to id.raw))) {
            workspace.showNotice(Notice("Savepoint taken"))
        }
    }

    suspend fun restore(revision: Revision) {
        settle()
        if (workspace.run("rev:restore", mapOf("id" to id.raw, "revId" to revision.revId.raw))) {
            workspace.showNotice(Notice("Restored"))
        }
    }

    suspend fun react(comment: CommentId) =
        workspace.run("comments:react", mapOf("id" to comment.raw, "delta" to 1.0))

    suspend fun removeComment(comment: CommentId) =
        workspace.run("comments:remove", mapOf("id" to comment.raw))

    suspend fun settle() {
        title.settle()
        body.settle()
    }

    fun reopen() {
        entry.reopen()
        body.reopen()
        revisions.reopen()
        commentsQuery?.reopen()
        title.retry()
    }

    suspend fun close() {
        settle()
        entry.close()
        body.close()
        revisions.close()
        commentsQuery?.close()
    }
}
