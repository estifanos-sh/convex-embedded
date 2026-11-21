import CryptoKit
import Foundation

/// Where this device keeps its store, and the application whose functions it runs: what
/// ``MobileConvexClient`` opens besides the deployment. The application is the pack the build put
/// in the app's bundle as `<name>.pack/`, which the client maps where it lies in the bundle.
public struct EmbeddedStore {
  /// The store's absolute path.
  public let path: String
  /// The pack's manifest in the app's bundle, the root the core installs.
  let root: String
  let key: String
  /// The directory the core writes the files behind local file URLs in, one per store.
  let cache: String
  /// The Keychain access group the store's key and the device key are kept in, nil for the app's own.
  let keychainAccessGroup: String?

  /// The store at `path` under Application Support's `convex-embedded` directory (or `path` itself
  /// when absolute), running the application the bundle holds as `name`. Touches no file: the
  /// client creates the directories when it opens the store. `keychainAccessGroup` places both
  /// Keychain items in that group, which an app extension sharing the store needs to read the
  /// app's key; a group the entitlements do not grant refuses the open `EMBEDDED_INVALID_ARGUMENT`.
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
      root: bundled.appendingPathComponent("\(name).pack/manifest").path,
      key: bundled.appendingPathComponent("\(name).key").path,
      cache: caches.appendingPathComponent("convex-embedded/files", isDirectory: true)
        .appendingPathComponent(SHA256.hash(data: Data(resolved.path.utf8)).prefix(8).map { String(format: "%02x", $0) }.joined()).path,
      keychainAccessGroup: keychainAccessGroup)
  }

  /// The store a client opens when its caller names none: `open()`, `embedded.store` running
  /// `convex-embedded.pack`.
  public static var `default`: EmbeddedStore { open() }

  func prepare() throws {
    try FileManager.default.createDirectory(
      at: URL(fileURLWithPath: path).deletingLastPathComponent(), withIntermediateDirectories: true)
  }
}
