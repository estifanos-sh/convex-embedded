import Foundation
import PackagePlugin

/// Packs the application's Convex functions into the app's bundle as `convex-embedded.pack/`, the
/// pack `EmbeddedStore.open()` names, by running `pack.ts` beside this file with `node` (24 or
/// later), which bundles them with the installed package's bundler and compiles them with its pack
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
      [try Application(from: context.xcodeProject.directory).pack(into: context.pluginWorkDirectory)]
    }
  }
#endif

extension Application {
  func pack(into work: Path) -> Command {
    let packer = Path(#filePath).removingLastComponent().appending("pack.ts")
    return .buildCommand(
      displayName: "Pack \(convex) into convex-embedded.pack",
      executable: Path("/usr/bin/env"),
      arguments: ["node", packer.string, root.string, convex, work.string, "convex-embedded"] + local,
      environment: ["PATH": Application.path],
      inputFiles: [packer, root.appending(Application.package)] + sources,
      outputFiles: [work.appending("convex-embedded.pack")])
  }
}
