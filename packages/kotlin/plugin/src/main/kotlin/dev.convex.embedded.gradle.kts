import com.android.build.api.variant.ApplicationAndroidComponentsExtension
import dev.convex.embedded.ConvexEmbeddedExtension
import dev.convex.embedded.ConvexEmbeddedTask
import dev.convex.embedded.GenerateConvexEmbedded
import dev.convex.embedded.PackConvexEmbedded
import dev.convex.embedded.overrides

/**
 * Packs the application's Convex functions into the assets `EmbeddedStore.open` reads: the pack's
 * directory, its manifest beside each section, which the client places under the app's files once.
 * Include this build in the app's settings and apply the plugin to the app module:
 *
 *     pluginManagement { includeBuild("<path to packages/kotlin>/plugin") }
 *     plugins { id("com.android.application"); id("dev.convex.embedded") }
 *
 * Its tasks run `platform.mjs` from the application's installation of
 * `@estifanos-sh/convex-embedded` with `node` (24 or later), which finds the application by the
 * rule the Vite and Metro adapters follow, bundles the device functions and compiles them with the
 * packer the package carries. `generateConvexEmbedded` writes the files the bundler generates
 * beside the functions (`embedded.generated.ts`, `embeddedTransport/`, `_embedded/`); run it after
 * changing the functions, then push them with `npx convex dev`.
 *
 * `root` is the nearest directory from the project's upward whose `node_modules` holds the
 * package, as Node resolves it; `convex` and `local` override the functions directory and the
 * device-only directories the package finds there, and `name` names the pack (default
 * `convex-embedded`).
 */
val embedded = extensions.create<ConvexEmbeddedExtension>("convexEmbedded")
embedded.root.convention(layout.dir(provider {
  generateSequence(layout.projectDirectory.asFile.canonicalFile) { it.parentFile }
    .firstOrNull { it.resolve("node_modules/@estifanos-sh/convex-embedded/package.json").isFile }
    ?: throw GradleException("no node_modules/@estifanos-sh/convex-embedded at or above ${layout.projectDirectory}")
}))
embedded.name.convention("convex-embedded")
val platform = embedded.root.file("node_modules/@estifanos-sh/convex-embedded/dist/internal/platform.mjs")

fun ConvexEmbeddedTask.application() {
  group = "convex embedded"
  root.set(embedded.root)
  convex.set(embedded.convex)
  local.set(embedded.local)
  program.set(platform)
}

tasks.register<GenerateConvexEmbedded>("generateConvexEmbedded") { application() }

val pack = tasks.register<PackConvexEmbedded>("packConvexEmbedded") {
  application()
  packName.set(embedded.name)
  val directories = providers.exec {
    commandLine(
      listOf("node", platform.get().asFile.path, "sources", embedded.root.get().asFile.path) +
        overrides(embedded.convex.orNull, embedded.local.get()),
    )
  }.standardOutput.asText.map { it.lines().filter(String::isNotEmpty) }
  sources.from(directories)
  assets.set(layout.buildDirectory.dir("generated/convexEmbedded/assets"))
}

pluginManager.withPlugin("com.android.application") {
  extensions.getByType<ApplicationAndroidComponentsExtension>().onVariants { variant ->
    variant.sources.assets?.addGeneratedSourceDirectory(pack, PackConvexEmbedded::assets)
  }
}
