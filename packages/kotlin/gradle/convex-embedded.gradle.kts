import com.android.build.api.variant.AndroidComponentsExtension
import javax.inject.Inject
import org.gradle.process.ExecOperations

/**
 * Packs the application's `convex/` into the assets `EmbeddedStore.open` reads: the pack's
 * directory, its manifest beside each section, which the client places under the app's files once.
 * Apply it from the app module, after the Android plugin:
 *
 *     apply(from = "<path to packages/kotlin>/gradle/convex-embedded.gradle.kts")
 *     convexEmbedded { root.set(rootProject.layout.projectDirectory.dir("..")) }
 *
 * It runs `pack.ts` with `node` (24 or later, which runs TypeScript as it is), which bundles the
 * device functions with the package's bundler and compiles them with the packer the package
 * carries (`dist/native/<target>/pack`). `root` is the directory whose `node_modules` hold
 * `@estifanos-sh/convex-embedded`; `convex` (default `convex`) is the application's Convex
 * directory under it, with its `schema.ts`, and `local` the device-only function directories.
 */
abstract class ConvexEmbeddedExtension {
  abstract val root: DirectoryProperty
  abstract val convex: Property<String>
  abstract val name: Property<String>
  abstract val local: ListProperty<String>
}

abstract class PackConvexEmbedded : DefaultTask() {
  @get:Internal abstract val root: DirectoryProperty
  @get:InputFiles @get:PathSensitive(PathSensitivity.NONE) abstract val sources: ConfigurableFileCollection
  @get:Input abstract val convex: Property<String>
  @get:Input abstract val name: Property<String>
  @get:Input abstract val local: ListProperty<String>
  @get:InputFile @get:PathSensitive(PathSensitivity.NONE) abstract val script: RegularFileProperty
  @get:OutputDirectory abstract val assets: DirectoryProperty
  @get:Inject abstract val exec: ExecOperations

  @TaskAction
  fun pack() {
    val app = root.get().asFile
    exec.exec {
      workingDir = app
      commandLine(
        listOf("node", script.get().asFile.path, app.path, convex.get(), assets.get().asFile.path, name.get()) +
          local.get().map { app.resolve(it).path },
      )
    }
  }
}

val embedded = extensions.create<ConvexEmbeddedExtension>("convexEmbedded")
embedded.convex.convention("convex")
embedded.name.convention("convex-embedded")

val pack = tasks.register<PackConvexEmbedded>("packConvexEmbedded") {
  root.set(embedded.root)
  convex.set(embedded.convex)
  name.set(embedded.name)
  local.set(embedded.local)
  sources.from(embedded.root.dir(embedded.convex), embedded.local.map { dirs -> dirs.map { embedded.root.dir(it) } })
  script.set(layout.file(provider { buildscript.sourceFile?.resolveSibling("pack.ts") }))
  assets.set(layout.buildDirectory.dir("generated/convexEmbedded/assets"))
}

extensions.getByType<AndroidComponentsExtension<*, *, *>>().onVariants { variant ->
  variant.sources.assets?.addGeneratedSourceDirectory(pack, PackConvexEmbedded::assets)
}
