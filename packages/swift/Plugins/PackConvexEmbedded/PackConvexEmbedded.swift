import Foundation
import PackagePlugin

/// docs/spec/runtime/swift.yaml, Plugins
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
    let signing = ProcessInfo.processInfo.environment[Application.signing].flatMap {
      $0.isEmpty ? nil : $0.hasPrefix("/") ? $0 : start.appending(subpath: $0).string
    }
    let name = ProcessInfo.processInfo.environment[Application.naming].flatMap {
      $0.isEmpty ? nil : $0
    } ?? "convex-embedded"
    return .buildCommand(
      displayName: "Pack the Convex functions into \(name).pack",
      executable: node,
      arguments: [program.string, "pack", root.string, work.string, name],
      environment: ["PATH": Application.path(of: node)]
        .merging(signing.map { [Application.signing: $0] } ?? [:]) { $1 },
      inputFiles: [program, root.appending(Application.package, "package.json")]
        + (signing.map { [Path($0)] } ?? []) + (try sources()),
      outputFiles: [work.appending("\(name).pack")]
        + (signing == nil ? [] : [work.appending("\(name).key")]))
  }
}
