import Foundation
import PackagePlugin

struct ApplicationError: Error, CustomStringConvertible {
  let description: String
}

/// docs/spec/runtime/swift.yaml, Plugins
struct Application {
  static let package = "node_modules/@estifanos-sh/convex-embedded"
  static let setting = "CONVEX_EMBEDDED_NODE"
  static let signing = "CONVEX_EMBEDDED_SIGNING_KEY_FILE"
  static let naming = "CONVEX_EMBEDDED_PACK_NAME"

  /// docs/spec/runtime/swift.yaml, Plugins
  let start: Path
  let root: Path
  let program: Path

  init(from start: Path) throws {
    self.start = start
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

  /// docs/spec/runtime/swift.yaml, Plugins
  @discardableResult
  func run(_ command: String, _ arguments: [String] = []) throws -> String {
    let node = try Application.node()
    let process = Process()
    let output = Pipe()
    let errors = Pipe()
    process.executableURL = URL(fileURLWithPath: node.string)
    process.arguments = [program.string, command, root.string] + arguments
    process.environment = ProcessInfo.processInfo.environment.merging([
      "PATH": Application.path(of: node)
    ]) {
      $1
    }
    process.standardOutput = output
    process.standardError = errors
    try process.run()
    var diagnostics = Data()
    let reading = DispatchGroup()
    reading.enter()
    DispatchQueue.global().async {
      diagnostics = errors.fileHandleForReading.readDataToEndOfFile()
      reading.leave()
    }
    let data = output.fileHandleForReading.readDataToEndOfFile()
    reading.wait()
    process.waitUntilExit()
    if process.terminationStatus != 0 {
      let message = String(decoding: diagnostics, as: UTF8.self).trimmingCharacters(
        in: .whitespacesAndNewlines)
      throw ApplicationError(
        description: "platform.mjs \(command) exited \(process.terminationStatus)"
          + (message.isEmpty ? "" : ":\n\(message)"))
    }
    return String(decoding: data, as: UTF8.self)
  }

  /// docs/spec/runtime/swift.yaml, Plugins
  func sources() throws -> [Path] {
    try run("sources").split(separator: "\n").map { Path(String($0)) }
  }

  /// docs/spec/runtime/swift.yaml, Node
  static func node() throws -> Path {
    let environment = ProcessInfo.processInfo.environment
    let home = environment["HOME"] ?? NSHomeDirectory()
    let files = FileManager.default
    var found: [String] = []
    if let named = environment[setting], !named.isEmpty {
      guard files.isExecutableFile(atPath: named) else {
        throw ApplicationError(
          description: "\(setting) names \(named), which is no executable file")
      }
      return Path(named)
    }
    found += (environment["PATH"] ?? "").split(separator: ":").map(String.init)
    found += [
      "/opt/homebrew/bin", "/usr/local/bin", "\(home)/.volta/bin",
      "\(home)/.local/share/fnm/aliases/default/bin",
      "\(home)/Library/Application Support/fnm/aliases/default/bin",
    ]
    let versions = "\(home)/.nvm/versions/node"
    found += ((try? files.contentsOfDirectory(atPath: versions)) ?? [])
      .sorted { $0.compare($1, options: .numeric) == .orderedDescending }
      .map { "\(versions)/\($0)/bin" }
    for directory in found where files.isExecutableFile(atPath: "\(directory)/node") {
      return Path("\(directory)/node")
    }
    throw ApplicationError(
      description:
        "no node 22.12 or later: set \(setting) to its path, or install it where Xcode finds it (\(found.joined(separator: ", ")))"
    )
  }

  static func path(of node: Path) -> String {
    ([node.removingLastComponent().string]
      + (ProcessInfo.processInfo.environment["PATH"] ?? "").split(separator: ":").map(String.init))
      .joined(separator: ":")
  }
}
