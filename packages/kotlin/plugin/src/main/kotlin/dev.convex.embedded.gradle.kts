import com.android.build.api.variant.ApplicationAndroidComponentsExtension
import dev.convex.embedded.ConvexEmbeddedExtension
import dev.convex.embedded.ConvexEmbeddedNode
import dev.convex.embedded.ConvexEmbeddedRoot
import dev.convex.embedded.ConvexEmbeddedTask
import dev.convex.embedded.GenerateConvexEmbedded
import dev.convex.embedded.PackConvexEmbedded
import dev.convex.embedded.overrides
import dev.convex.embedded.path

/**
 * Packs the application's Convex functions into the assets `EmbeddedStore.open` reads: the pack's
 * directory, its manifest beside each section, stored uncompressed, which the client maps where
 * they lie in the package.
 * Include this build in the app's settings and apply the plugin to the app module:
 *
 *     pluginManagement { includeBuild("<path to packages/kotlin>/plugin") }
 *     plugins { id("com.android.application"); id("dev.convex.embedded") }
 *
 * Its tasks run `platform.mjs` from the application's installation of
 * `@estifanos-sh/convex-embedded` with `node` (22.12 or later; the file `CONVEX_EMBEDDED_NODE` names,
 * else the first on `PATH`, in Homebrew's, `/usr/local`'s, Volta's, fnm's or nvm's directory),
 * which finds the application by the
 * rule the Vite and Metro adapters follow, bundles the device functions and compiles them with the
 * packer the package carries; `packConvexEmbedded<Variant>` is one task a variant. `generateConvexEmbedded` writes the files the bundler generates
 * beside the functions (`_embedded/`); run it after
 * changing the functions, then push them with `npx convex dev`.
 *
 * `root` is the nearest directory from the project's upward whose `node_modules` holds the
 * package, as Node resolves it; `convex` and `local` override the functions directory and the
 * device-only directories the package finds there, `relays` lists the relays the application's
 * devices link through in a session (the adapters' `peers.relays`, which `generateConvexEmbedded`
 * writes), and `name` names the pack (default `convex-embedded`). `signingKeyFile` is the developer's Ed25519 private key, a PKCS #8 PEM file
 * (`signingKeyFile = file("signing.pem")`), an input of the pack task: the pack's manifest is signed with it and its public half is bundled beside the pack as
 * `<name>.key`, the key the device verifies every pack it installs under.
 */
val embedded = extensions.create<ConvexEmbeddedExtension>("convexEmbedded")
embedded.root.convention(layout.dir(providers.of(ConvexEmbeddedRoot::class) {
  parameters.directory.set(layout.projectDirectory)
}.map(::File)))
embedded.name.convention("convex-embedded")
val platform = embedded.root.file("node_modules/@estifanos-sh/convex-embedded/dist/internal/platform.mjs")
val located = providers.of(ConvexEmbeddedNode::class) {}

fun ConvexEmbeddedTask.application() {
  group = "convex embedded"
  root.set(embedded.root)
  convex.set(embedded.convex)
  local.set(embedded.local)
  program.set(platform)
  node.set(located)
}

tasks.register<GenerateConvexEmbedded>("generateConvexEmbedded") {
  application()
  relays.set(embedded.relays)
}

val listing = providers.exec {
  isIgnoreExitValue = true
  environment("PATH", path(located.get()))
  commandLine(
    listOf(located.get(), platform.get().asFile.path, "sources", embedded.root.get().asFile.path) +
      overrides(embedded.convex.orNull, embedded.local.get()),
  )
}
val functions = listing.result.flatMap { result ->
  listing.standardOutput.asText.zip(listing.standardError.asText) { output, errors ->
    if (result.exitValue != 0) throw GradleException("platform.mjs sources exited ${result.exitValue}:\n$errors")
    output.lines().filter(String::isNotEmpty)
  }
}

pluginManager.withPlugin("com.android.application") {
  extensions.getByType<ApplicationAndroidComponentsExtension>().onVariants { variant ->
    val pack = tasks.register<PackConvexEmbedded>("packConvexEmbedded${variant.name.replaceFirstChar(Char::uppercase)}") {
      application()
      packName.set(embedded.name)
      signingKeyFile.set(embedded.signingKeyFile)
      sources.from(functions)
    }
    variant.sources.assets?.addGeneratedSourceDirectory(pack, PackConvexEmbedded::assets)
    // Stored, so the core maps each file where it lies in the package and never copies it.
    variant.androidResources.noCompress.addAll(".sec", "manifest")
  }
}
