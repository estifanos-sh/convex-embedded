import Foundation
import PackagePlugin

/// Writes the files the bundler generates beside the application's Convex functions
/// (`embedded.generated.ts`, `embeddedTransport/`, `_embedded/`), as the Vite and Metro
/// adapters do, by running the installed package's `platform.mjs` with `node` (24 or later). Run it
/// after changing the functions, then push them with `npx convex dev`. ``Application`` says which
/// application.
@main
struct GenerateConvexEmbedded: CommandPlugin {
  func performCommand(context: PluginContext, arguments: [String]) async throws {
    try Application(from: context.package.directory).run("generate")
  }
}

#if canImport(XcodeProjectPlugin)
  import XcodeProjectPlugin

  extension GenerateConvexEmbedded: XcodeCommandPlugin {
    func performCommand(context: XcodePluginContext, arguments: [String]) throws {
      try Application(from: context.xcodeProject.directory).run("generate")
    }
  }
#endif
