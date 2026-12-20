// Copyright 2024 Convex, Inc. Licensed under the Apache License, Version 2.0 (LICENSE).
// Modified by Estifanos, LLC from https://github.com/get-convex/convex-mobile/blob/main/android/convexmobile/src/main/java/dev/convex/android/errors.kt:
// the package is sh.estifanos.convex.embedded, and ServerError and InternalError gain an error
// code and refusal. See NOTICE.

package sh.estifanos.convex.embedded

import kotlin.Exception

/// docs/spec/runtime/kotlin.yaml, Thrown
class ServerError(
    message: String,
    cause: Exception? = null,
    val code: EmbeddedErrorCode? = null,
    val refusal: String? = null,
) : Exception(message, cause) {
    companion object {
        fun from(exception: ClientException.ServerException): ServerError =
            ServerError(exception.msg, exception)

        fun from(exception: ClientException.EmbeddedException): ServerError =
            ServerError(exception.msg, exception, exception.code, exception.refusal)
    }
}

/// docs/spec/runtime/kotlin.yaml, Shape, Thrown
class ConvexError(message: String, val data: String, cause: Exception? = null) :
    Exception(message, cause) {
    companion object {
        fun from(exception: ClientException.ConvexException): ConvexError =
            ConvexError(exception.message, exception.data, exception)
    }
}

/// docs/spec/runtime/kotlin.yaml, Thrown
class InternalError(
    message: String,
    cause: Throwable? = null,
    val code: EmbeddedErrorCode? = null,
) : Exception(message, cause) {
    companion object {
        fun from(exception: ClientException.InternalException): InternalError =
            InternalError(exception.msg, exception)
    }
}

/// docs/spec/runtime/kotlin.yaml, Thrown
fun ClientException.toError() = when (this) {
    is ClientException.ConvexException -> ConvexError.from(this)
    is ClientException.InternalException -> InternalError.from(this)
    is ClientException.ServerException -> ServerError.from(this)
    is ClientException.EmbeddedException -> ServerError.from(this)
}