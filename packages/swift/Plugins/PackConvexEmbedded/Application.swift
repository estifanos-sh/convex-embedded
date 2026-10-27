import Foundation
import PackagePlugin

struct ApplicationError: Error, CustomStringConvertible {
  let description: String
}

/// The application a plugin packs or generates for. Its root is the nearest directory from `start`
/// upward whose `node_modules` holds `@estifanos-sh/convex-embedded`, as Node resolves the package;
/// the rest (the functions directory, the device-only functions) is the package's own rule, which
/// `platform.mjs` in that installation applies, the one the Vite and Metro adapters follow.
struct Application {
  static let package = "node_modules/@estifanos-sh/convex-embedded"
  // An Xcode build inherits launchd's PATH, which holds neither Homebrew's nor the node installer's
  // directory.
  static let installed = ["/opt/homebrew/bin", "/usr/local/bin"]

  let root: Path
  let program: Path

  init(from start: Path) throws {
    var directory = start
    while !FileManager.default.fileExists(
      atPath: directory.appending(Application.package, "package.json").string)
    {
      let parent = directory.removingLastComponent()
      if parent == directory {
        throw ApplicationError(
          description: "no node_modules/@estifanos-sh/convex-embedded at or above \(start)")
      }
      directory = parent
    }
    root = directory
    program = root.appending(Application.package, "dist", "internal", "platform.mjs")
  }

  /// Runs `platform.mjs` with `arguments` after the command and the root, answering its output.
  @discardableResult
  func run(_ command: String, _ arguments: [String] = []) throws -> String {
    let process = Process()
    let output = Pipe()
    process.executableURL = URL(fileURLWithPath: "/usr/bin/env")
    process.arguments = ["node", program.string, command, root.string] + arguments
    process.environment = ProcessInfo.processInfo.environment.merging(["PATH": Application.path]) {
      $1
    }
    process.standardOutput = output
    try process.run()
    let data = output.fileHandleForReading.readDataToEndOfFile()
    process.waitUntilExit()
    if process.terminationStatus != 0 {
      throw ApplicationError(
        description: "platform.mjs \(command) exited \(process.terminationStatus)")
    }
    return String(decoding: data, as: UTF8.self)
  }

  /// Every file under the functions and device-only directories.
  func sources() throws -> [Path] {
    try run("sources").split(separator: "\n").flatMap { directory in
      FileManager.default.enumerator(
        at: URL(fileURLWithPath: String(directory)), includingPropertiesForKeys: nil)?
        .compactMap { ($0 as? URL)?.path }.map(Path.init) ?? []
    }
  }

  static var path: String {
    ([ProcessInfo.processInfo.environment["PATH"]].compactMap { $0 } + installed)
      .joined(separator: ":")
  }
}
