// Copyright 2024 Convex, Inc. Licensed under the Apache License, Version 2.0 (LICENSE).
// Modified by Estifanos, LLC from https://github.com/get-convex/convex-mobile/blob/main/android/convexmobile/src/main/java/dev/convex/android/errors.kt:
// the package is sh.estifanos.convex.embedded, and a failure carrying one of the store's codes is a
// ConvexError whose data names it. See NOTICE.

package sh.estifanos.convex.embedded

import kotlin.Exception
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.put

/// docs/spec/runtime/kotlin.yaml, Thrown
class ServerError(message: String, cause: Exception? = null) : Exception(message, cause) {
    companion object {
        fun from(exception: ClientException.ServerException): ServerError =
            ServerError(exception.msg, exception)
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
class InternalError(message: String, cause: Throwable? = null) : Exception(message, cause) {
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
}

/// docs/spec/errors/codes.yaml, Typed; docs/spec/runtime/kotlin.yaml, Thrown
@PublishedApi
internal fun embeddedData(code: String, message: String, refusal: String? = null, kept: String? = null): String =
    buildJsonObject {
        put("code", code)
        put("message", message)
        if (refusal != null) put("refusal", refusal)
        if (kept != null) put("data", Json.parseToJsonElement(kept))
    }.toString()

/// docs/spec/errors/codes.yaml, Typed; docs/spec/runtime/kotlin.yaml, Thrown
fun EmbeddedErrorCode.Companion.decode(data: String): EmbeddedErrorCode? {
    val code = runCatching { (Json.parseToJsonElement(data).jsonObject["code"] as? JsonPrimitive)?.content }
        .getOrNull() ?: return null
    return EmbeddedErrorCode.entries.firstOrNull { it.code == code }
}