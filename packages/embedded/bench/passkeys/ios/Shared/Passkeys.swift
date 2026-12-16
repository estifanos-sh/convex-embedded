import Foundation

/// The bench's synced passkeys (`packages/embedded/bench/p2p/passkey.ts`): a file a username in
/// `directory`, on the Mac every simulator of a run shares, as iCloud Keychain hands one user's
/// passkey to each of their phones. Never shipped: only the bench builds this project.
enum Passkeys {
  static let directory = URL(fileURLWithPath: "/tmp/convex-embedded-passkeys")

  /// One passkey, in the file layout `passkey.ts` reads and writes.
  struct Held: Codable {
    struct Key: Codable {
      var kty = "EC"
      var crv = "P-256"
      let x: String
      let y: String
      let d: String
    }

    let id: String
    let user: String
    let name: String
    let rpId: String
    let key: Key
  }

  static func write(_ held: Held) throws {
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    try JSONEncoder().encode(held).write(to: directory.appending(path: "\(held.name).json"), options: .atomic)
  }
}

enum Base64URL {
  static func encode(_ data: Data) -> String {
    data.base64EncodedString().replacingOccurrences(of: "+", with: "-")
      .replacingOccurrences(of: "/", with: "_").replacingOccurrences(of: "=", with: "")
  }
}
