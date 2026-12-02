package dev.convex.embedded.notes

import android.os.SystemClock
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonElement

/**
 * A page's title as the field shows it, each keystroke written by `pages:editTitle` as
 * the edit from what the field showed before, laid onto the title the device holds, as the web and
 * Expo demos write it (`demos/notes/lib/title.ts`). A keystroke typed while a write runs is written
 * once that write commits, so writes never overlap and the latest text always lands. The edit
 * returns the string it wrote, which stands as the held title until a read newer than the write
 * arrives.
 */
class Title(
    private val scope: CoroutineScope,
    private val edit: suspend (base: String?, next: String, view: String) -> String?,
) {
    private class Desired(val next: String, val base: String?, val since: Long)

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
    private var desired: Desired? = null
    private var failed: Failed? = null
    private var drain: Job? = null
    private var view = ""
    private var reads = 0

    /** A keystroke: the field now shows [next]. */
    fun type(next: String) {
        if (next == draft) return
        val base = draft
        draft = next
        write(next, base)
    }

    /** A read of the title, shown unless a typed value is still to be written. */
    fun read(title: String) {
        view = title
        reads++
        if (!saving && failed == null && title != draft) draft = title
    }

    fun retry() = write(draft, null)

    /** Returns once every keystroke typed so far is committed or has failed. */
    suspend fun settle() {
        drain?.join()
    }

    private fun write(next: String, base: String?) {
        val from = failed?.base ?: base
        failed = null
        failure = null
        val held = desired
        desired = Desired(next, held?.base ?: from, held?.since ?: SystemClock.elapsedRealtimeNanos())
        if (drain != null) return
        saving = true
        drain = scope.launch { run() }
    }

    private suspend fun run() {
        while (true) {
            val job = desired ?: break
            desired = null
            val seen = reads
            try {
                val written = edit(job.base, job.next, view)
                if (written != null && reads == seen) view = written
                committed?.invoke(job.since)
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                desired = null
                failed = Failed(job.base)
                failure = describe(error)
            }
        }
        drain = null
        saving = false
        settled?.invoke()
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
    val children: Children = Children(),
) {
    @Serializable
    data class Rich(val text: String, val marks: List<JsonElement>)

    @Serializable
    data class Children(val blocks: List<String>? = null)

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
