import Foundation
import PackagePlugin

/// Packs the application's Convex functions into the app's bundle as `convex-embedded.pack/`, the
/// pack `EmbeddedStore.open()` names, by running the installed package's `platform.mjs` with `node`
/// (24 or later), which bundles them with the package's bundler and compiles them with its pack
/// compiler. ``Application`` says which application.
@main
struct PackConvexEmbedded: BuildToolPlugin {
  func createBuildCommands(context: PluginContext, target: Target) throws -> [Command] {
    [try Application(from: context.package.directory).pack(into: context.pluginWorkDirectory)]
  }
}

#if canImport(XcodeProjectPlugin)
  import XcodeProjectPlugin

  extension PackConvexEmbedded: XcodeBuildToolPlugin {
    func createBuildCommands(context: XcodePluginContext, target: XcodeTarget) throws -> [Command] {
      [
        try Application(from: context.xcodeProject.directory).pack(
          into: context.pluginWorkDirectory)
      ]
    }
  }
#endif

extension Application {
  func pack(into work: Path) throws -> Command {
    let node = try Application.node()
    return .buildCommand(
      displayName: "Pack the Convex functions into convex-embedded.pack",
      executable: node,
      arguments: [program.string, "pack", root.string, work.string, "convex-embedded"],
      environment: ["PATH": Application.path(of: node)],
      inputFiles: [program, root.appending(Application.package, "package.json")] + (try sources()),
      outputFiles: [work.appending("convex-embedded.pack")])
  }
}
