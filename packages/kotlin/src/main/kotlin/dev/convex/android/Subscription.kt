package dev.convex.android

import android.util.Log
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException
import kotlinx.coroutines.CancellableContinuation
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.suspendCancellableCoroutine

/**
 * The query [name]'s results as [ConvexClient.subscribe] hands them to each collector: the
 * subscription opens as collecting starts and is cancelled as it ends.
 */
@PublishedApi
internal fun <T> subscription(
    client: MobileConvexClientInterface,
    name: String,
    args: Map<String, Any?>?,
    decode: (String) -> T,
): Flow<Result<T>> = flow {
    val results = Results(decode)
    val handle = client.subscribe(name, args?.mapValues { it.value.toJsonElement().toString() } ?: mapOf(), results)
    try {
        while (true) emit(results.next())
    } finally {
        handle.cancel()
    }
}

/**
 * One collector's results: it takes the newest answer the core gave since it last took one, as
 * Convex's client hands a subscriber the latest result. A value that cannot be decoded ends the collection with a
 * [CancellationException] whose cause it is, as Convex's client cancels its flow.
 */
private class Results<T>(private val decode: (String) -> T) : QuerySubscriber, TypedSubscriber {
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
        decoded(value)()
    }

    override fun decoded(value: String): () -> Unit {
        try {
            val data = decode(value)
            return { send(Result.success(data)) }
        } catch (e: Throwable) {
            // Don't catch when https://github.com/mozilla/uniffi-rs/issues/2194 is fixed.
            // Ideally any unchecked exception that happens here goes uncaught and triggers
            // a crash, as it's likely a developer error related to mishandling the JSON
            // data.
            val message = "error handling data from FFI"
            Log.e("QuerySubscriber.onUpdate", message, e)
            return { end(CancellationException(message, e)) }
        }
    }

    override fun onEmbeddedError(error: ClientException.EmbeddedException) {
        send(Result.failure(ServerError.from(error)))
    }

    override fun onError(message: String, value: String?) {
        if (value == null) {
            // This is a server error of some sort.
            send(Result.failure(ServerError(message)))
        } else {
            // An application specific error thrown in a Convex backend function.
            send(Result.failure(ConvexError(message, value)))
        }
    }
}
