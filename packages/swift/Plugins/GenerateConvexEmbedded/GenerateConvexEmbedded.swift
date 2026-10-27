import Foundation
import PackagePlugin

/// Writes the files the bundler generates beside the application's Convex functions
/// (`embedded.generated.ts`, `embeddedSearch.ts`, `embeddedTransport/`), as the Vite and Metro
/// adapters do, by running `generate.ts` beside this file with `node` (24 or later). Run it after
/// changing the functions, then push them with `npx convex dev`. ``Application`` says which
/// application.
@main
struct GenerateConvexEmbedded: CommandPlugin {
  func performCommand(context: PluginContext, arguments: [String]) async throws {
    try Application(from: context.package.directory).generate()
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

extension Application {
  func generate() throws {
    let process = Process()
    process.executableURL = URL(fileURLWithPath: "/usr/bin/env")
    process.arguments =
      ["node", Path(#filePath).removingLastComponent().appending("generate.ts").string, root.string, convex]
      + local
    process.environment = ProcessInfo.processInfo.environment.merging(["PATH": Application.path]) { $1 }
    try process.run()
    process.waitUntilExit()
    if process.terminationStatus != 0 {
      throw ApplicationError(description: "generate.ts exited \(process.terminationStatus)")
    }
  }
}
