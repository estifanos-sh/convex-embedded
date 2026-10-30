import Foundation
import PackagePlugin

/// Packs the application's Convex functions into the app's bundle as `<name>.pack/`, the pack
/// `EmbeddedStore.open(name:)` names (`CONVEX_EMBEDDED_PACK_NAME`, default `convex-embedded`), by
/// running the installed package's `platform.mjs` with `node`
/// (22.12 or later), which bundles them with the package's bundler and compiles them with its pack
/// compiler. ``Application`` says which application. With the Ed25519 private key (a PKCS #8
/// PEM file) that `CONVEX_EMBEDDED_SIGNING_KEY_FILE` names, a relative path read from the package's
/// or Xcode project's directory, it signs the pack and bundles the public half as
/// `<name>.key`.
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
