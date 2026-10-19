package dev.convex.android

import android.content.Context
import dev.convex.embedded.EmbeddedApp
import dev.convex.embedded.wire.DataFile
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
                data = icu(context),
            )
            val requested = File(path)
            val resolved = if (requested.isAbsolute) requested else File(File(context.filesDir, NAME), path)
            resolved.parentFile?.mkdirs()
            return EmbeddedStore(resolved.absolutePath, application)
        }

        /**
         * The ICU data the library carries as an uncompressed asset: the application's package file
         * and the range of it the asset is, which the core maps in place.
         */
        private fun icu(context: Context): DataFile {
            val asset = try {
                context.assets.openFd("icu.dat")
            } catch (error: java.io.FileNotFoundException) {
                throw IllegalStateException(
                    "icu.dat is missing or compressed in the APK: add androidResources { noCompress += \"dat\" } to the application.",
                    error,
                )
            }
            return asset.use { DataFile(context.packageCodePath, it.startOffset, it.length) }
        }

        /** The store a client opens when its caller names none: the application's own context. */
        internal fun default(): EmbeddedStore = open(EmbeddedContext.application)
    }
}
