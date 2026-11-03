package dev.convex.android

import android.content.Context
import android.content.res.AssetManager
import java.io.File

/**
 * Where this device keeps its store, and the application whose functions it runs: what
 * [MobileConvexClient] opens besides the deployment. The application is the build's assets: the
 * pack the Gradle plugin packed under `<name>.pack/`, its manifest beside each section, stored
 * uncompressed, which the client maps where it lies in the app's package.
 */
class EmbeddedStore internal constructor(
    /** The store's absolute path. */
    val path: String,
    internal val assets: AssetManager,
    internal val key: String,
    /** The pack's manifest inside the app's package, the root the core installs. */
    internal val root: String,
    /** The directory the core writes the files behind local file URLs in, one per store. */
    internal val cache: String,
    internal val application: Context,
) {
    companion object {
        private const val NAME = "convex-embedded"
        private const val STORE = "embedded.store"

        /**
         * The store at [path] under the app's `files/convex-embedded` directory (or [path] itself when
         * absolute), running the application in its assets named [name]. Creates the store's parent
         * directory.
         */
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

        /** The store a client opens when its caller names none: the application's own context. */
        internal fun default(): EmbeddedStore = open(EmbeddedContext.application)
    }
}
