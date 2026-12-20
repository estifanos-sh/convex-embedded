import com.android.build.api.variant.ApplicationAndroidComponentsExtension
import sh.estifanos.convex.embedded.ConvexEmbeddedExtension
import sh.estifanos.convex.embedded.ConvexEmbeddedNode
import sh.estifanos.convex.embedded.ConvexEmbeddedRoot
import sh.estifanos.convex.embedded.ConvexEmbeddedTask
import sh.estifanos.convex.embedded.GenerateConvexEmbedded
import sh.estifanos.convex.embedded.PackConvexEmbedded
import sh.estifanos.convex.embedded.overrides
import sh.estifanos.convex.embedded.path

/// docs/spec/runtime/kotlin.yaml, Packed, Located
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
    // docs/spec/runtime/kotlin.yaml, Packed
    variant.androidResources.noCompress.addAll(".sec", "manifest")
  }
}
