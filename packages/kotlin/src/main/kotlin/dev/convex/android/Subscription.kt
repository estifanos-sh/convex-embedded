package dev.convex.android

import android.util.Log
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException
import kotlinx.coroutines.CancellableContinuation
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.serialization.DeserializationStrategy
import kotlinx.serialization.json.JsonElement

@PublishedApi
internal fun <T> subscription(
    client: MobileConvexClientInterface,
    name: String,
    args: Map<String, Any?>?,
    deserializer: DeserializationStrategy<T>,
): Flow<Result<T>> = flow {
    val results = Results(deserializer)
    val handle = client.subscribe(name, args?.mapValues { it.value.toJsonElement().toString() } ?: mapOf(), results)
    try {
        while (true) emit(results.next())
    } finally {
        handle.cancel()
    }
}

private class Results<T>(private val deserializer: DeserializationStrategy<T>) : QuerySubscriber, TypedSubscriber {
    private var latest: Result<T>? = null
    private var ended: Throwable? = null
    private var waiting: CancellableContinuation<Result<T>>? = null

    suspend fun next(): Result<T> {
        synchronized(this) {
            latest?.also { latest = null }?.let { return it }
            ended?.let { throw it }
        }
        return suspendCancellableCoroutine { taker ->
            val next: Result<T>?
            val error: Throwable?
            synchronized(this) {
                next = latest.also { latest = null }
                error = if (next == null) ended else null
                if (next == null && error == null) waiting = taker
            }
            when {
                next != null -> taker.resume(next)
                error != null -> taker.resumeWithException(error)
                else -> taker.invokeOnCancellation { synchronized(this) { if (waiting === taker) waiting = null } }
            }
        }
    }

    private fun send(result: Result<T>) {
        val taker = synchronized(this) {
            if (ended != null) return
            waiting?.also { waiting = null } ?: run {
                latest = result
                return
            }
        }
        taker.resume(result)
    }

    private fun end(error: Throwable) {
        val taker = synchronized(this) {
            if (ended != null) return
            ended = error
            waiting.also { waiting = null }
        }
        taker?.resumeWithException(error)
    }

    override fun onUpdate(value: String) {
        decoded { jsonApi.decodeFromString(deserializer, value) }()
    }

    override fun decoded(tree: JsonElement, memo: Memo): () -> Unit = decoded { memo.decode(deserializer, tree) }

    private fun decoded(decode: () -> T): () -> Unit {
        try {
            val data = decode()
            return { send(Result.success(data)) }
        } catch (e: Throwable) {
            // Don't catch when https://github.com/mozilla/uniffi-rs/issues/2194 is fixed.
            val message = "error handling data from FFI"
            // A decoding failure's message quotes the answer's JSON, which may hold a code or a
            // sealed value's plaintext (docs/spec/fields/sealed.yaml, Recorded).
            Log.e("QuerySubscriber.onUpdate", "$message: ${e::class.java.name}")
            return { end(CancellationException(message, e)) }
        }
    }

    override fun onEmbeddedError(error: ClientException.EmbeddedException) {
        send(Result.failure(ServerError.from(error)))
    }

    override fun onError(message: String, value: String?) {
        if (value == null) {
            send(Result.failure(ServerError(message)))
        } else {
            send(Result.failure(ConvexError(message, value)))
        }
    }
}
