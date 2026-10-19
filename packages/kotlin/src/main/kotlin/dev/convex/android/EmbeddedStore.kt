package dev.convex.android

import android.content.Context
import dev.convex.embedded.EmbeddedApp
import java.io.File

/**
 * Where this device keeps its store, and the application whose functions it runs: what
 * [MobileConvexClient] opens besides the deployment. The application is the build's three files
 * (`<name>.pack`, `<name>.schema` and `<name>.hash`) in the app's assets.
 */
class EmbeddedStore(val path: String, val application: EmbeddedApp) {
    companion object {
        private const val NAME = "convex-embedded"

        /** The store at `path` under the app's files, running the application in its assets named `name`. */
        fun open(context: Context, path: String = NAME, name: String = NAME): EmbeddedStore {
            val assets = context.assets
            val application = EmbeddedApp.decode(
                pack = assets.open("$name.pack").use { it.readBytes() },
                schema = assets.open("$name.schema").use { it.readBytes() },
                moduleGraphHash = assets.open("$name.hash").use { it.readBytes().decodeToString() },
            )
            val requested = File(path)
            val resolved = if (requested.isAbsolute) requested else File(File(context.filesDir, NAME), path)
            resolved.parentFile?.mkdirs()
            return EmbeddedStore(resolved.absolutePath, application)
        }

        /** The store a client opens when its caller names none: the application's own context. */
        internal fun default(): EmbeddedStore = open(EmbeddedContext.application)
    }
}
