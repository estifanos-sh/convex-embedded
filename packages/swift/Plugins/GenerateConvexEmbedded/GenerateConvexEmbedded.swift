import Foundation
import PackagePlugin

/// docs/spec/runtime/swift.yaml, Plugins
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
