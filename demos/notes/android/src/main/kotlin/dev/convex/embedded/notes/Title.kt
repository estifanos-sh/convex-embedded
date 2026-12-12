package dev.convex.embedded.notes

import androidx.compose.runtime.derivedStateOf
import android.os.SystemClock
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonElement

/**
 * A page's or a block's text as the field shows it, each keystroke written as the edit from what
 * the field showed before (`base`) to what it shows, which the write's handler lays onto the text
 * as its run reads it (`pages:editTitle`, `blocks:type`), as the web and Expo demos write it
 * (`demos/notes/lib/title.ts`). The device holds no text of its own to lay an edit on: a read can
 * predate a write still landing. Each keystroke's write starts as it is typed, never held behind
 * one still running, so a mutation reaches the client at once: the client runs a device's writes
 * in the order they were made and keeps each from its call (docs/spec/principles.yaml, NoLoss).
 */
class Title(
    private val scope: CoroutineScope,
    private val edit: suspend (base: String?, next: String) -> Unit,
) {
    /**
     * Where this field's writes stand. Every write has a serial; a write's edit holds every edit
     * typed since write `since`: its own, or, sent while a write failed, that failed write's on.
     */
    private sealed interface Write {
        data object Settled : Write

        /** [writes] still to resolve, of which [newest] was sent last and holds every edit since [since]. */
        data class Sent(val writes: Int, val newest: Long, val since: Long) : Write

        /**
         * A write failed: the draft typed over [base], from write [since] on, is still unwritten,
         * whatever the [writes] still to resolve answer, until the next write carries it.
         */
        data class Failed(val base: String?, val since: Long, val failure: Failure, val writes: Int) : Write
    }

    var draft by mutableStateOf("")
        private set
    private var write by mutableStateOf<Write>(Write.Settled)
    val saving: Boolean
        get() = when (val now = write) {
            Write.Settled -> false
            is Write.Sent -> true
            is Write.Failed -> now.writes > 0
        }
    /**
     * Derived, so a reader is told only when the failure itself changes: each keystroke moves
     * [write] from settled to sent and back, and a page reads every block's failure.
     */
    private val failed = derivedStateOf { (write as? Write.Failed)?.failure }
    val failure: Failure?
        get() = failed.value
    var committed: ((Long) -> Unit)? = null

    /** Told once every keystroke typed so far is committed or has failed. */
    var settled: (() -> Unit)? = null
    private var serial = 0L

    /** Ends once every write started so far has resolved. */
    private var last: Job? = null

    /** A keystroke: the field now shows [next]. */
    fun type(next: String) {
        if (next == draft) return
        val base = draft
        draft = next
        write(next, base)
    }

    /** A read of the title, shown unless a typed value is still to be written. */
    fun read(title: String) {
        if (write == Write.Settled && title != draft) draft = title
    }

    /** Writes the draft again after a write failed; nothing otherwise. */
    fun retry() {
        if (write is Write.Failed) write(draft, null)
    }

    /** Returns once every keystroke typed so far is committed or has failed. */
    suspend fun settle() {
        last?.join()
    }

    private fun write(next: String, base: String?) {
        val sent = ++serial
        val (from, since) = when (val now = write) {
            Write.Settled -> {
                write = Write.Sent(1, sent, sent)
                base to sent
            }
            is Write.Sent -> {
                write = Write.Sent(now.writes + 1, sent, sent)
                base to sent
            }
            is Write.Failed -> {
                write = Write.Sent(now.writes + 1, sent, now.since)
                now.base to now.since
            }
        }
        val started = SystemClock.elapsedRealtimeNanos()
        val before = last
        // Undispatched, the edit runs on the caller's thread up to its first suspension, so writes
        // reach the client in the order they were typed.
        last = scope.launch(start = CoroutineStart.UNDISPATCHED) {
            val error = try {
                edit(from, next)
                null
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                error
            }
            before?.join()
            write = answered(write, sent, since, from, error)
            if (error == null) committed?.invoke(started)
            if (!saving) settled?.invoke()
        }
    }

    /**
     * [now] once write [serial], holding the edits since [since] from [from], is answered. A
     * failure leaves the draft unwritten unless a newer write already holds every edit it held.
     */
    private fun answered(now: Write, serial: Long, since: Long, from: String?, error: Exception?): Write = when (now) {
        Write.Settled -> now
        is Write.Failed -> if (error == null) now.copy(writes = now.writes - 1) else now.copy(failure = explain(error), writes = now.writes - 1)
        is Write.Sent -> when {
            error != null && (now.newest == serial || now.since > since) -> Write.Failed(from, since, explain(error), now.writes - 1)
            now.writes == 1 -> Write.Settled
            else -> now.copy(writes = now.writes - 1)
        }
    }
}

/**
 * A block row as `pages:blocks` returns it. A private space's block keeps its text and props in
 * `sealed`, opened for this device; [content] and [props] read whichever the row holds.
 */
@Serializable
data class BlockRow(
    @SerialName("_id") val id: String,
    val type: String,
    @SerialName("props") val plainProps: Map<String, JsonElement> = emptyMap(),
    @SerialName("content") val plainContent: Rich = Rich("", emptyList()),
    val sealed: Sealed? = null,
    val table: JsonElement? = null,
) {
    @Serializable
    data class Rich(val text: String, val marks: List<JsonElement>)

    @Serializable
    data class Sealed(val content: Rich, val props: Map<String, JsonElement> = emptyMap())

    val content: Rich
        get() = sealed?.content ?: plainContent

    val props: Map<String, JsonElement>
        get() = sealed?.props ?: plainProps

    /** Whether the block holds text the editor edits: not a table, a file or a divider. */
    val line: Boolean
        get() = table == null && type !in setOf("image", "video", "audio", "file", "divider")
}

/**
 * A row of `pages:outline`: the order of [parent]'s children, or of the page's top level when
 * [parent] is absent.
 */
@Serializable
data class OrderRow(val parent: String? = null, val blocks: List<String> = emptyList())
