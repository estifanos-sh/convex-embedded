import Foundation
import PackagePlugin

/// Writes the files the bundler generates beside the application's Convex functions
/// (`_embedded/`), as the Vite and Metro
/// adapters do, by running the installed package's `platform.mjs` with `node` (22.12 or later). Run it
/// after changing the functions, then push them with `npx convex dev`. ``Application`` says which
/// application. The plugin may write the package directory alone (the Xcode project's, in Xcode);
/// where the functions lie elsewhere, `swift package --allow-writing-to-directory <functions
/// directory> generate-convex-embedded` allows that directory too. `--relay <url>` (repeated) names a
/// relay the application's devices link through in a session, as the adapters' `peers.relays`.
@main
struct GenerateConvexEmbedded: CommandPlugin {
  func performCommand(context: PluginContext, arguments: [String]) async throws {
    try Application(from: context.package.directory).generate(arguments)
  }
}

extension Application {
  func generate(_ arguments: [String]) throws {
    var extractor = ArgumentExtractor(arguments)
    let relays = extractor.extractOption(named: "relay").flatMap { ["--relay", $0] }
    do {
      try run("generate", relays)
    } catch let error as ApplicationError where error.description.contains("EPERM") {
      throw ApplicationError(
        description:
          "\(error.description)\nthe plugin may write the package directory only; allow the functions directory with `swift package --allow-writing-to-directory <directory> generate-convex-embedded`"
      )
    }
  }
}

#if canImport(XcodeProjectPlugin)
  import XcodeProjectPlugin

  extension GenerateConvexEmbedded: XcodeCommandPlugin {
    func performCommand(context: XcodePluginContext, arguments: [String]) throws {
      try Application(from: context.xcodeProject.directory).generate(arguments)
    }
  }
#endif
