package dev.convex.embedded

import javax.inject.Inject
import org.gradle.api.DefaultTask
import org.gradle.api.file.ConfigurableFileCollection
import org.gradle.api.file.DirectoryProperty
import org.gradle.api.file.RegularFileProperty
import org.gradle.api.provider.ListProperty
import org.gradle.api.provider.Property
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

/** The `convexEmbedded` settings of the `dev.convex.embedded` plugin. */
abstract class ConvexEmbeddedExtension {
  abstract val root: DirectoryProperty
  abstract val convex: Property<String>
  abstract val name: Property<String>
  abstract val local: ListProperty<String>
}

abstract class ConvexEmbeddedTask : DefaultTask() {
  @get:Internal abstract val root: DirectoryProperty
  @get:Input @get:Optional abstract val convex: Property<String>
  @get:Input abstract val local: ListProperty<String>
  @get:InputFile @get:PathSensitive(PathSensitivity.NONE) abstract val program: RegularFileProperty
  @get:Inject abstract val exec: ExecOperations

  protected fun run(command: String, vararg arguments: String) {
    val app = root.get().asFile
    exec.exec {
      workingDir = app
      commandLine(
        listOf("node", program.get().asFile.path, command, app.path, *arguments) +
          overrides(convex.orNull, local.get()),
      )
    }
  }
}

abstract class PackConvexEmbedded : ConvexEmbeddedTask() {
  @get:InputFiles @get:PathSensitive(PathSensitivity.RELATIVE) abstract val sources: ConfigurableFileCollection
  @get:Input abstract val packName: Property<String>
  @get:OutputDirectory abstract val assets: DirectoryProperty

  @TaskAction
  fun pack() = run("pack", assets.get().asFile.path, packName.get())
}

abstract class GenerateConvexEmbedded : ConvexEmbeddedTask() {
  @TaskAction
  fun generate() = run("generate")
}

fun overrides(convex: String?, local: List<String>): List<String> =
  listOfNotNull(convex).flatMap { listOf("--convex", it) } + local.flatMap { listOf("--local", it) }
