import Foundation
import PackagePlugin

struct ApplicationError: Error, CustomStringConvertible {
  let description: String
}

/// The application a plugin packs or generates for: its root, the nearest directory from `start`
/// upward whose `node_modules` holds `@estifanos-sh/convex-embedded`; its Convex directory,
/// `convex.json`'s `functions` there or `convex`; and its device-only functions, `local` there
/// when present.
struct Application {
  static let package = "node_modules/@estifanos-sh/convex-embedded/package.json"
  // An Xcode build inherits launchd's PATH, which holds neither Homebrew's nor the node installer's
  // directory.
  static let installed = ["/opt/homebrew/bin", "/usr/local/bin"]

  let root: Path
  let convex: String
  let local: [String]

  init(from start: Path) throws {
    var directory = start
    while !FileManager.default.fileExists(atPath: directory.appending(Application.package).string) {
      let parent = directory.removingLastComponent()
      if parent == directory {
        throw ApplicationError(
          description: "no node_modules/@estifanos-sh/convex-embedded at or above \(start)")
      }
      directory = parent
    }
    root = directory
    convex = try Application.functions(root.appending("convex.json")) ?? "convex"
    var isDirectory: ObjCBool = false
    let present = FileManager.default.fileExists(
      atPath: root.appending("local").string, isDirectory: &isDirectory)
    local = present && isDirectory.boolValue ? ["local"] : []
  }

  static func functions(_ file: Path) throws -> String? {
    guard let data = FileManager.default.contents(atPath: file.string) else { return nil }
    let json = try JSONSerialization.jsonObject(with: data) as? [String: Any]
    return json?["functions"] as? String
  }

  /// Every file under the Convex and device-only directories.
  var sources: [Path] {
    ([convex] + local).flatMap { name in
      FileManager.default.enumerator(
        at: URL(fileURLWithPath: root.appending(name).string), includingPropertiesForKeys: nil)?
        .compactMap { ($0 as? URL)?.path }.map(Path.init) ?? []
    }
  }

  static var path: String {
    ([ProcessInfo.processInfo.environment["PATH"]].compactMap { $0 } + installed)
      .joined(separator: ":")
  }
}
