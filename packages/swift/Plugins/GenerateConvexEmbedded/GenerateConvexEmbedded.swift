import Foundation
import PackagePlugin

/// Writes the files the bundler generates beside the application's Convex functions
/// (`embedded.generated.ts`, `embeddedTransport/`, `_embedded/`), as the Vite and Metro
/// adapters do, by running the installed package's `platform.mjs` with `node` (24 or later). Run it
/// after changing the functions, then push them with `npx convex dev`. ``Application`` says which
/// application. The plugin may write the package directory alone (the Xcode project's, in Xcode);
/// where the functions lie elsewhere, `swift package --allow-writing-to-directory <functions
/// directory> generate-convex-embedded` allows that directory too.
@main
struct GenerateConvexEmbedded: CommandPlugin {
  func performCommand(context: PluginContext, arguments: [String]) async throws {
    try Application(from: context.package.directory).generate()
  }
}

extension Application {
  func generate() throws {
    do {
      try run("generate")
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
      try Application(from: context.xcodeProject.directory).generate()
    }
  }
#endif
