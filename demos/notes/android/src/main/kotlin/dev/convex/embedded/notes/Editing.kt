package dev.convex.embedded.notes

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
    /** The base of a write that failed: the draft it was typed over is still unwritten. */
    private class Failed(val base: String?)

    var draft by mutableStateOf("")
        private set
    var saving by mutableStateOf(false)
        private set
    var failure by mutableStateOf<String?>(null)
        private set
    var committed: ((Long) -> Unit)? = null

    /** Told once every keystroke typed so far is committed or has failed. */
    var settled: (() -> Unit)? = null
    private var failed: Failed? = null
    private var writes = 0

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
        if (!saving && failed == null && title != draft) draft = title
    }

    fun retry() = write(draft, null)

    /** Returns once every keystroke typed so far is committed or has failed. */
    suspend fun settle() {
        last?.join()
    }

    private fun write(next: String, base: String?) {
        val from = failed?.base ?: base
        failed = null
        failure = null
        writes++
        saving = true
        val since = SystemClock.elapsedRealtimeNanos()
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
            writes--
            if (error == null) {
                committed?.invoke(since)
            } else {
                if (failed == null) failed = Failed(from)
                failure = describe(error)
            }
            if (writes == 0) {
                saving = false
                settled?.invoke()
            }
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
