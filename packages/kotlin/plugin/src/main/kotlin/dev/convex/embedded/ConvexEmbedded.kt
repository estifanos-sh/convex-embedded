package dev.convex.embedded

import javax.inject.Inject
import org.gradle.api.DefaultTask
import org.gradle.api.file.ConfigurableFileCollection
import org.gradle.api.file.DirectoryProperty
import org.gradle.api.file.RegularFileProperty
import org.gradle.api.GradleException
import java.io.File
import org.gradle.api.provider.ListProperty
import org.gradle.api.provider.Property
import org.gradle.api.provider.ValueSource
import org.gradle.api.provider.ValueSourceParameters
import org.gradle.api.tasks.Input
import org.gradle.api.tasks.InputFile
import org.gradle.api.tasks.InputFiles
import org.gradle.api.tasks.Internal
import org.gradle.api.tasks.Optional
import org.gradle.api.tasks.OutputDirectory
import org.gradle.api.tasks.PathSensitive
import org.gradle.api.tasks.PathSensitivity
import org.gradle.api.tasks.TaskAction
import org.gradle.process.ExecOperations
import org.gradle.process.ExecSpec

/** The `convexEmbedded` settings of the `dev.convex.embedded` plugin. */
abstract class ConvexEmbeddedExtension {
  abstract val root: DirectoryProperty
  abstract val convex: Property<String>
  abstract val name: Property<String>
  abstract val signingKeyFile: RegularFileProperty
  abstract val local: ListProperty<String>
  abstract val relays: ListProperty<String>
}

abstract class ConvexEmbeddedTask : DefaultTask() {
  @get:Internal abstract val root: DirectoryProperty
  @get:Input @get:Optional abstract val convex: Property<String>
  @get:Input abstract val local: ListProperty<String>
  @get:InputFile @get:PathSensitive(PathSensitivity.NONE) abstract val program: RegularFileProperty
  @get:Internal abstract val node: Property<String>
  @get:Inject abstract val exec: ExecOperations

  protected fun run(command: String, vararg arguments: String, environ: ExecSpec.() -> Unit = {}) {
    val app = root.get().asFile
    val executable = node.get()
    exec.exec {
      workingDir = app
      environment("PATH", path(executable))
      environ()
      commandLine(
        listOf(executable, program.get().asFile.path, command, app.path, *arguments) +
          overrides(convex.orNull, local.get()),
      )
    }
  }
}

abstract class PackConvexEmbedded : ConvexEmbeddedTask() {
  @get:InputFiles @get:PathSensitive(PathSensitivity.RELATIVE) abstract val sources: ConfigurableFileCollection
  @get:Input abstract val packName: Property<String>
  @get:InputFile @get:Optional @get:PathSensitive(PathSensitivity.NONE) abstract val signingKeyFile: RegularFileProperty
  @get:OutputDirectory abstract val assets: DirectoryProperty

  @TaskAction
  fun pack() = run("pack", assets.get().asFile.path, packName.get()) {
    signingKeyFile.orNull?.let { environment("CONVEX_EMBEDDED_SIGNING_KEY_FILE", it.asFile.path) }
  }
}

abstract class GenerateConvexEmbedded : ConvexEmbeddedTask() {
  @get:Input abstract val relays: ListProperty<String>

  @TaskAction
  fun generate() = run("generate", *relays.get().flatMap { listOf("--relay", it) }.toTypedArray())
}

fun overrides(convex: String?, local: List<String>): List<String> =
  listOfNotNull(convex).flatMap { listOf("--convex", it) } + local.flatMap { listOf("--local", it) }

/** `node`'s directory first, then the `PATH` the build inherited. */
fun path(node: String): String =
  listOfNotNull(File(node).parent, System.getenv("PATH")).joinToString(File.pathSeparator)

/**
 * The nearest directory from `directory` upward whose `node_modules` holds the package, as Node
 * resolves it. A value source, so the search is part of what the configuration cache checks.
 */
abstract class ConvexEmbeddedRoot : ValueSource<String, ConvexEmbeddedRoot.Parameters> {
  interface Parameters : ValueSourceParameters {
    val directory: DirectoryProperty
  }

  override fun obtain(): String {
    val start = parameters.directory.get().asFile.canonicalFile
    return generateSequence(start) { it.parentFile }
      .firstOrNull { it.resolve("node_modules/@estifanos-sh/convex-embedded/package.json").isFile }
      ?.path
      ?: throw GradleException("no node_modules/@estifanos-sh/convex-embedded at or above $start")
  }
}

/**
 * The `node` a build runs. A Dock-launched Android Studio hands Gradle's daemon launchd's `PATH`,
 * which holds none of the directories a version manager or an installer puts it in, so the search
 * is, in order: the file `CONVEX_EMBEDDED_NODE` names, `PATH`, Homebrew's and the installer's
 * directories, Volta, fnm's default version, and the newest version nvm installed.
 */
abstract class ConvexEmbeddedNode : ValueSource<String, ValueSourceParameters.None> {
  override fun obtain(): String {
    val environment = System.getenv()
    val home = environment["HOME"] ?: System.getProperty("user.home")
    val named = environment["CONVEX_EMBEDDED_NODE"]?.takeIf { it.isNotEmpty() }
    if (named != null) {
      if (!File(named).canExecute()) throw GradleException("CONVEX_EMBEDDED_NODE names $named, which is no executable file")
      return named
    }
    val versions = File(home, ".nvm/versions/node").list().orEmpty()
      .sortedWith { left, right -> compare(right, left) }
      .map { "$home/.nvm/versions/node/$it/bin" }
    val directories =
      (environment["PATH"] ?: "").split(File.pathSeparator).filter { it.isNotEmpty() } +
        listOf(
          "/opt/homebrew/bin",
          "/usr/local/bin",
          "$home/.volta/bin",
          "$home/.local/share/fnm/aliases/default/bin",
          "$home/Library/Application Support/fnm/aliases/default/bin",
        ) + versions
    return directories.map { File(it, "node") }.firstOrNull { it.canExecute() }?.path
      ?: throw GradleException(
        "no node 22.12 or later: set CONVEX_EMBEDDED_NODE to its path, or install it where Gradle finds it (${directories.joinToString(", ")})",
      )
  }

  private fun compare(left: String, right: String): Int {
    val a = left.trimStart('v').split('.').map { it.toIntOrNull() ?: 0 }
    val b = right.trimStart('v').split('.').map { it.toIntOrNull() ?: 0 }
    for (i in 0 until maxOf(a.size, b.size)) {
      val order = a.getOrElse(i) { 0 }.compareTo(b.getOrElse(i) { 0 })
      if (order != 0) return order
    }
    return 0
  }
}
