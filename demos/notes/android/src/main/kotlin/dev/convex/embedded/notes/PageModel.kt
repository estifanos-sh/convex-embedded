package dev.convex.embedded.notes

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.text.input.InputTransformation
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.ui.text.TextRange
import sh.estifanos.convex.embedded.EmbeddedErrorCode
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn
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

    /**
     * The page's comments, this device's unsent one on it (`local/comments:draft`) and the saves
     * of it as typed: held while the sheet shows, and closed by the overlay that replaces it.
     */
    data class Comments(val list: Pages<CommentRow>, val draft: Live<String>, val drafts: Drafts) : PageOverlay {
        fun reopen() {
            list.reopen()
            draft.reopen()
        }

        fun close() {
            list.close()
            draft.close()
            drafts.close()
        }
    }

    data object Share : PageOverlay

    data object IconPicker : PageOverlay

    data class Tags(val draft: String = "") : PageOverlay

    data object ConfirmTrash : PageOverlay
}

/**
 * A draft's saves as it is typed: one consumer runs them one after another, so a later keystroke's
 * save never reaches the client before an earlier one's. Only the newest unsaved body waits, and
 * [close] lets it run before the consumer ends.
 */
class Drafts(scope: CoroutineScope, private val save: suspend (String) -> Unit) {
    private val typed = Channel<String>(Channel.CONFLATED)

    init {
        scope.launch { for (body in typed) save(body) }
    }

    fun keep(body: String) {
        typed.trySend(body)
    }

    fun close() {
        typed.close()
    }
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

    /** A key typed into the title: the block holding the caret takes it while focus follows it there. */
    val titleInput = InputTransformation {
        val to = body.caretBlock
        if (to != null) {
            val change = Change(originalText.toString(), asCharSequence().toString())
            revertAllChanges()
            to.put(change.end - change.prefix, change.inserted)
            return@InputTransformation
        }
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
        mapOf("id" to id.raw, "paginationOpts" to mapOf("numItems" to Lists.PAGE, "cursor" to null)),
    )

    /** Every edit of the page and its blocks that wasn't saved, newest first, dismissed or not. */
    val refused = client.pages<Unsaved>(scope, "rev:refused", mapOf("place" to id.raw), numItems = Lists.PAGE)

    /** The page's card of Home's "Not saved" (`rev:notice`), held while the page is. */
    private val notice = client.live<Unsaved?>(scope, "rev:notice", mapOf("place" to id.raw))

    /**
     * The page's newest refusal its person has not dismissed. A write the device ran is refused
     * only as a revision of the row it wrote, never through its call
     * (docs/spec/runtime/client.yaml); a locked page's block edit is refused on the block's row.
     * Dismiss clears this and Home's card alike.
     */
    val refusal: StateFlow<Unsaved?> = notice.state
        .map { state -> state.valueOrNull }
        .stateIn(scope, SharingStarted.Eagerly, null)

    val phase: StateFlow<PagePhase> =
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
        }.stateIn(scope, SharingStarted.Eagerly, PagePhase.Asked)

    private val _overlay = MutableStateFlow<PageOverlay>(PageOverlay.None)
    val overlay: StateFlow<PageOverlay> = _overlay.asStateFlow()

    val failure: StateFlow<Failure?> = combine(title.failure, body.failure) { titleErr, bodyErr -> titleErr ?: bodyErr }
        .stateIn(scope, SharingStarted.Eagerly, null)

    private val entryWatch = scope.launch { entry.state.collect { syncTitleFromEntry() } }

    @OptIn(ExperimentalFoundationApi::class)
    private fun syncTitleFromEntry() {
        val next = entry.value?.page?.title?.opened ?: return
        if (titleField.text.toString() != title.draft) return
        title.read(next)
        if (title.failure.value != null) return
        val first = !titleInitialized
        titleInitialized = true
        val was = titleField.text.toString()
        if (was != next) {
            val change = Change(was, next)
            titleField.edit {
                val kept = selection
                replace(change.prefix, change.end, change.inserted)
                selection = TextRange(change.map(kept.start), change.map(kept.end))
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

    fun review(refusal: Unsaved) {
        workspace.go(Route.History(id, space, refusal.revId))
    }

    fun openComments() {
        if (_overlay.value is PageOverlay.Comments) return
        show(
            PageOverlay.Comments(
                client.pages<CommentRow>(scope, "comments:list", mapOf("page" to id.raw), numItems = Lists.PAGE),
                client.live<String>(scope, "local/comments:draft", mapOf("page" to id.raw)),
                Drafts(scope) { body -> workspace.run("local/comments:save", mapOf("page" to id.raw, "body" to body)) },
            ),
        )
    }

    fun openOverlay(next: PageOverlay) {
        show(next)
    }

    fun closeOverlay() {
        show(PageOverlay.None)
    }

    /** Moves to `next`, closing what the comments sheet it leaves held. */
    private fun show(next: PageOverlay) {
        val left = _overlay.value
        if (left is PageOverlay.Comments && left !== next) left.close()
        _overlay.value = next
    }

    fun updateTagDraft(draft: String) {
        val current = _overlay.value
        if (current is PageOverlay.Tags) _overlay.value = current.copy(draft = draft)
    }

    /** Adds `text` as a comment; answers whether it was written. */
    suspend fun comment(text: String): Boolean =
        workspace.run("comments:create", mapOf("space" to space.raw, "page" to id.raw, "body" to text))

    /** Keeps `body` as this device's unsent comment on the page; an empty one keeps none. */
    fun keepDraft(body: String) {
        val current = _overlay.value
        if (current is PageOverlay.Comments) current.drafts.keep(body)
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
        show(PageOverlay.None)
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
        refused.reopen()
        notice.reopen()
        val current = _overlay.value
        if (current is PageOverlay.Comments) current.reopen()
        title.retry()
    }

    suspend fun close() {
        settle()
        entryWatch.cancel()
        entry.close()
        body.close()
        revisions.close()
        refused.close()
        notice.close()
        show(PageOverlay.None)
    }
}
