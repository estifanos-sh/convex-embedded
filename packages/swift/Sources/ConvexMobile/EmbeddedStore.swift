import Foundation

/// Where this device keeps its store, and the application whose functions it runs: what
/// ``MobileConvexClient`` opens besides the deployment. The application is the pack the build put
/// in the app's bundle as `<name>.pack/`, which the client places under Application Support once,
/// off the calling thread, when it opens the store.
public struct EmbeddedStore {
  public let path: String
  let pack: String
  let placed: String

  /// The store at `path` under Application Support, running the application the bundle holds
  /// as `name`.
  public static func open(path: String = "convex-embedded", name: String = "convex-embedded") -> EmbeddedStore {
    let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
      .appendingPathComponent("convex-embedded", isDirectory: true)
    let resolved = path.hasPrefix("/") ? URL(fileURLWithPath: path) : support.appendingPathComponent(path)
    let bundled = Bundle.main.resourceURL ?? Bundle.main.bundleURL
    return EmbeddedStore(
      path: resolved.path, pack: bundled.appendingPathComponent("\(name).pack").path,
      placed: support.appendingPathComponent("\(name).pack").path)
  }

  /// The store a client opens when its caller names none.
  public static var `default`: EmbeddedStore { open() }

  func prepare() throws {
    let files = FileManager.default
    try files.createDirectory(
      at: URL(fileURLWithPath: path).deletingLastPathComponent(), withIntermediateDirectories: true)
    try files.createDirectory(
      at: URL(fileURLWithPath: placed).deletingLastPathComponent(), withIntermediateDirectories: true)
  }
}
