package dev.convex.android

import android.content.Context
import dev.convex.embedded.EmbeddedApp
import java.io.File

/**
 * Where this device keeps its store, and the application whose functions it runs: what
 * [MobileConvexClient] opens besides the deployment. The application is the build's assets: the
 * installed pack (`<name>.pack/`, its manifest beside each section), `<name>.schema` and
 * `<name>.hash`.
 */
class EmbeddedStore(val path: String, val application: EmbeddedApp) {
    companion object {
        private const val NAME = "convex-embedded"
        private const val MANIFEST = "manifest"

        /** The store at `path` under the app's files, running the application in its assets named `name`. */
        fun open(context: Context, path: String = NAME, name: String = NAME): EmbeddedStore {
            val assets = context.assets
            val application = EmbeddedApp.decode(
                root = place(context, "$name.pack"),
                schema = assets.open("$name.schema").use { it.readBytes() },
                moduleGraphHash = assets.open("$name.hash").use { it.readBytes().decodeToString() },
            )
            val requested = File(path)
            val resolved = if (requested.isAbsolute) requested else File(File(context.filesDir, NAME), path)
            resolved.parentFile?.mkdirs()
            return EmbeddedStore(resolved.absolutePath, application)
        }

        /**
         * The installed pack the assets carry under `pack`, placed under the app's files, where the
         * core maps its sections: a section is named by its digest, so one already there is kept,
         * and the manifest, written last, is always the assets' own; a file the assets lack is deleted.
         * Answers the manifest's path.
         */
        private fun place(context: Context, pack: String): String {
            val dir = File(File(context.filesDir, NAME), pack)
            dir.mkdirs()
            val files = context.assets.list(pack).orEmpty()
            for (file in files.filter { it != MANIFEST } + MANIFEST) {
                val placed = File(dir, file)
                if (file != MANIFEST && placed.exists()) continue
                val part = File(dir, "$file.part")
                context.assets.open("$pack/$file").use { input -> part.outputStream().use { input.copyTo(it) } }
                check(part.renameTo(placed)) { "the device pack's file $file could not be placed" }
            }
            dir.listFiles()?.filter { it.name !in files }?.forEach { it.deleteRecursively() }
            return File(dir, MANIFEST).absolutePath
        }

        /** The store a client opens when its caller names none: the application's own context. */
        internal fun default(): EmbeddedStore = open(EmbeddedContext.application)
    }
}
