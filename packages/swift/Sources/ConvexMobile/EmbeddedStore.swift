import CryptoKit
import Foundation

/// docs/spec/runtime/swift.yaml, Located
public struct EmbeddedStore {
  /// docs/spec/runtime/swift.yaml, Located
  public let path: String
  /// docs/spec/runtime/host.yaml, Selected
  let name: String
  /// docs/spec/runtime/swift.yaml, Located
  let root: String
  let key: String
  /// docs/spec/runtime/swift.yaml, Located
  let cache: String
  /// docs/spec/runtime/swift.yaml, Located
  let keychainAccessGroup: String?

  /// docs/spec/runtime/swift.yaml, Located
  public static func open(
    path: String = "embedded.store", name: String = "convex-embedded", keychainAccessGroup: String? = nil
  ) -> EmbeddedStore {
    let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
      .appendingPathComponent("convex-embedded", isDirectory: true)
    let resolved = path.hasPrefix("/") ? URL(fileURLWithPath: path) : support.appendingPathComponent(path)
    let bundled = Bundle.main.resourceURL ?? Bundle.main.bundleURL
    let caches = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0]
    return EmbeddedStore(
      path: resolved.path,
      name: named(resolved, in: support),
      root: bundled.appendingPathComponent("\(name).pack/manifest").path,
      key: bundled.appendingPathComponent("\(name).key").path,
      cache: caches.appendingPathComponent("convex-embedded/files", isDirectory: true)
        .appendingPathComponent(SHA256.hash(data: Data(resolved.path.utf8)).prefix(8).map { String(format: "%02x", $0) }.joined()).path,
      keychainAccessGroup: keychainAccessGroup)
  }

  /// docs/spec/runtime/host.yaml, Selected
  public static func named(_ store: URL, in directory: URL) -> String {
    let to = canonical(store)
    let from = canonical(directory)
    let shared = zip(from, to).prefix { $0 == $1 }.count
    return (Array(repeating: "..", count: from.count - shared) + to[shared...]).joined(separator: "/")
  }

  /// docs/spec/runtime/host.yaml, Selected
  static func canonical(_ url: URL) -> [String] {
    var head = url.standardizedFileURL
    var tail: [String] = []
    while head.pathComponents.count > 1 {
      if let real = realpath(head.path, nil) {
        defer { free(real) }
        return URL(fileURLWithPath: String(cString: real)).pathComponents + tail.reversed()
      }
      tail.append(head.lastPathComponent)
      head.deleteLastPathComponent()
    }
    return head.pathComponents
  }

  /// docs/spec/runtime/swift.yaml, Located
  public static var `default`: EmbeddedStore { open() }

  func prepare() throws {
    try FileManager.default.createDirectory(
      at: URL(fileURLWithPath: path).deletingLastPathComponent(), withIntermediateDirectories: true)
  }
}
