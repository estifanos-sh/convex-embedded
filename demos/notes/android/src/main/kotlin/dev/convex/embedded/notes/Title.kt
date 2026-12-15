package dev.convex.embedded.notes

import android.os.SystemClock
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.doubleOrNull

/**
 * A page's or a block's text as its field shows it, each keystroke written as the edit from what
 * the field showed before (`base`) to what it shows (`demos/notes/lib/title.ts`). Each keystroke's
 * write starts as it is typed so writes reach the client in order (`docs/spec/principles.yaml, NoLoss`).
 */
class Title(
    private val scope: CoroutineScope,
    private val edit: suspend (base: String?, next: String) -> Unit,
) {
    private sealed interface Write {
        data object Settled : Write

        data class Sent(val writes: Int, val newest: Long, val since: Long) : Write

        data class Failed(val base: String?, val since: Long, val failure: Failure, val writes: Int) : Write
    }

    var draft: String = ""
        private set

    private var write: Write = Write.Settled
    private val _failure = MutableStateFlow<Failure?>(null)
    val failure: StateFlow<Failure?> = _failure.asStateFlow()

    val saving: Boolean
        get() = when (val now = write) {
            Write.Settled -> false
            is Write.Sent -> true
            is Write.Failed -> now.writes > 0
        }

    private var serial = 0L
    private var last: Job? = null

    fun type(next: String) {
        if (next == draft) return
        val base = draft
        draft = next
        send(next, base)
    }

    /**
     * A read of the text, taken as the draft unless a write failed: every read is handed after the
     * writes already made, each keystroke's call made before [type] returns
     * (`docs/spec/queries/watches.yaml, Taken`), and a failed draft is kept until written again
     * (`docs/spec/principles.yaml, NoLoss`).
     */
    fun read(title: String): Boolean {
        if (write !is Write.Failed && title != draft) {
            draft = title
            return true
        }
        return false
    }

    /** The field now shows `text`, which a structural write (a split) made: no keystroke writes it. */
    fun shown(text: String) {
        draft = text
    }

    fun retry() {
        if (write is Write.Failed) send(draft, null)
    }

    suspend fun settle() {
        last?.join()
    }

    private fun send(next: String, base: String?) {
        val sent = ++serial
        val (from, since) = when (val now = write) {
            Write.Settled -> {
                update(Write.Sent(1, sent, sent))
                base to sent
            }
            is Write.Sent -> {
                update(Write.Sent(now.writes + 1, sent, sent))
                base to sent
            }
            is Write.Failed -> {
                update(Write.Sent(now.writes + 1, sent, now.since))
                now.base to now.since
            }
        }
        val before = last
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
            update(answered(write, sent, since, from, error))
        }
    }

    private fun update(next: Write) {
        write = next
        _failure.value = when (next) {
            is Write.Failed -> next.failure
            Write.Settled, is Write.Sent -> null
        }
    }

    private fun answered(now: Write, serial: Long, since: Long, from: String?, error: Exception?): Write =
        when (now) {
            Write.Settled -> now
            is Write.Failed -> if (error == null) now.copy(writes = now.writes - 1) else now.copy(failure = explain(error), writes = now.writes - 1)
            is Write.Sent -> when {
                error != null && (now.newest == serial || now.since > since) -> Write.Failed(from, since, explain(error), now.writes - 1)
                now.writes == 1 -> Write.Settled
                else -> now.copy(writes = now.writes - 1)
            }
        }
}

/** A block row; a private block this device cannot open reads as [LOCKED] (docs/spec/fields/sealed.yaml, Delivered). */
@Serializable
data class BlockRow(
    @SerialName("_id") val id: BlockId,
    /** The key the block was made under, which every write to it names it by. */
    val key: String,
    val type: String,
    @SerialName("props") private val sealedProps: Sealed<Map<String, JsonElement>>,
    @SerialName("content") private val sealedContent: Sealed<Rich>,
    val table: JsonElement? = null,
) {
    @Serializable
    data class Rich(val text: String, val marks: List<JsonElement>)

    private val held: Pair<Rich, Map<String, JsonElement>> by lazy {
        if (sealedContent is Sealed.Open && sealedProps is Sealed.Open) {
            sealedContent.value to sealedProps.value
        } else {
            Rich(LOCKED, emptyList()) to emptyMap()
        }
    }

    val content: Rich
        get() = held.first

    val props: Map<String, JsonElement>
        get() = held.second

    val line: Boolean
        get() = table == null && type !in setOf("image", "video", "audio", "file", "divider")
}

@Serializable
data class OrderRow(val parent: BlockId? = null, val blocks: List<BlockId> = emptyList())

data class Mark(val from: Int, val to: Int, val key: String, val value: JsonElement)

fun marks(rich: BlockRow.Rich): List<Mark> =
    rich.marks.mapNotNull { element ->
        val fields = when (element) {
            is JsonObject -> element
            else -> return@mapNotNull null
        }
        val from = (fields["from"] as? JsonPrimitive)?.doubleOrNull?.toInt() ?: return@mapNotNull null
        val to = (fields["to"] as? JsonPrimitive)?.doubleOrNull?.toInt() ?: return@mapNotNull null
        val key = fields.stringField("key") ?: return@mapNotNull null
        Mark(from, to, key, fields["value"] ?: JsonPrimitive(true))
    }

fun utf16(text: String, scalar: Int): Int =
    if (scalar <= 0) 0 else runCatching { text.offsetByCodePoints(0, scalar) }.getOrDefault(text.length)
