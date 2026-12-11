package dev.convex.android

import android.content.Context
import android.content.res.AssetManager
import java.io.File

/// docs/spec/runtime/kotlin.yaml, Store
class EmbeddedStore internal constructor(
    /// docs/spec/runtime/kotlin.yaml, Store
    val path: String,
    internal val assets: AssetManager,
    internal val key: String,
    /// docs/spec/runtime/kotlin.yaml, Store
    internal val root: String,
    /// docs/spec/runtime/kotlin.yaml, Store
    internal val cache: String,
    internal val application: Context,
) {
    companion object {
        private const val NAME = "convex-embedded"
        private const val STORE = "embedded.store"

        /// docs/spec/runtime/kotlin.yaml, Store
        fun open(context: Context, path: String = STORE, name: String = NAME): EmbeddedStore {
            val files = File(context.filesDir, NAME)
            val requested = File(path)
            val resolved = if (requested.isAbsolute) requested else File(files, path)
            resolved.parentFile?.mkdirs()
            val root = "${context.applicationInfo.sourceDir}!/assets/$name.pack/manifest"
            val cache = File(context.cacheDir, "$NAME/files/${Integer.toHexString(resolved.absolutePath.hashCode())}")
            return EmbeddedStore(
                resolved.absolutePath,
                context.assets,
                "$name.key",
                root,
                cache.absolutePath,
                context.applicationContext,
            )
        }

        /// docs/spec/runtime/kotlin.yaml, Store
        internal fun default(): EmbeddedStore = open(EmbeddedContext.application)
    }
}
