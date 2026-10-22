package dev.convex.android

import kotlin.Exception

/**
 * An exception that may be thrown or included in a [Result] when an unexpected error occurs calling
 * a Convex backend function.
 *
 * A failure that carries one of Convex Embedded's error codes has its [code], and the [refusal] it
 * names when it names one; both are null for a failure of the deployment's own, and for every
 * failure a subscription reports. Branch on [code], never on the message.
 */
class ServerError(
    message: String,
    cause: Exception? = null,
    val code: String? = null,
    val refusal: String? = null,
) : Exception(message, cause) {
    companion object {
        /** The [ServerError] of a handler's error, with no code. */
        fun from(exception: ClientException.ServerException): ServerError =
            ServerError(exception.msg, exception)

        /** The [ServerError] of a coded failure, carrying its [code] and [refusal]. */
        fun from(exception: ClientException.EmbeddedException): ServerError =
            ServerError(exception.msg, exception, exception.code, exception.refusal)
    }
}

/**
 * An exception that may be thrown or included in a [Result] when a `ConvexError` is thrown in a
 * backend function.
 *
 * A [ConvexError] represents an application specific error and the [data] field may carry JSON
 * encoded application specific payload. In simple cases it is a JSON encoded [String], but it can
 * be any sort of JSON object you want to include to carry information about the error.
 *
 * See the
 * [published documentation](https://docs.convex.dev/functions/error-handling/application-errors)
 * for more information.
 */
class ConvexError(message: String, val data: String, cause: Exception? = null) :
    Exception(message, cause) {
    companion object {
        /** The [ConvexError] carrying the exception's [data]. */
        fun from(exception: ClientException.ConvexException): ConvexError =
            ConvexError(exception.message, exception.data, exception)
    }
}

/**
 * An exception thrown when an internal error occurs in the mobile Convex client code.
 */
class InternalError(message: String, cause: Throwable? = null) : Exception(message, cause) {
    companion object {
        /** The [InternalError] of the exception's message. */
        fun from(exception: ClientException.InternalException): InternalError =
            InternalError(exception.msg, exception)
    }
}

/** The error [ConvexClient] throws for this exception: a coded one is a [ServerError] with its code. */
fun ClientException.toError() = when (this) {
    is ClientException.ConvexException -> ConvexError.from(this)
    is ClientException.InternalException -> InternalError.from(this)
    is ClientException.ServerException -> ServerError.from(this)
    is ClientException.EmbeddedException -> ServerError.from(this)
}