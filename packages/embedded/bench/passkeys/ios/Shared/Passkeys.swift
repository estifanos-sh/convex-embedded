import AuthenticationServices
import CryptoKit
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

    var signing: P256.Signing.PrivateKey? {
      Base64URL.decode(key.d).flatMap { try? P256.Signing.PrivateKey(rawRepresentation: $0) }
    }

    var identity: ASPasskeyCredentialIdentity? {
      guard let credential = Base64URL.decode(id), let handle = Base64URL.decode(user) else { return nil }
      return ASPasskeyCredentialIdentity(
        relyingPartyIdentifier: rpId, userName: name, credentialID: credential, userHandle: handle,
        recordIdentifier: name)
    }
  }

  static func all() -> [Held] {
    let files = (try? FileManager.default.contentsOfDirectory(at: directory, includingPropertiesForKeys: nil)) ?? []
    return files.filter { $0.pathExtension == "json" }.compactMap { file in
      (try? Data(contentsOf: file)).flatMap { try? JSONDecoder().decode(Held.self, from: $0) }
    }
  }

  static func find(_ credential: Data) -> Held? {
    all().first { $0.id == Base64URL.encode(credential) }
  }

  static func write(_ held: Held) throws {
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    try JSONEncoder().encode(held).write(to: directory.appending(path: "\(held.name).json"), options: .atomic)
  }

  /// Every held passkey listed in the system's identity store, so the passkey sheet offers it; `nil`
  /// on a simulator, which runs no identity store service: a call there waits for good, and the
  /// sheet lists the provider under "Other accounts" without it (`UITests/Sheets.swift`).
  static func publish() async throws -> Int? {
    #if targetEnvironment(simulator)
      return nil
    #else
      let identities = all().compactMap(\.identity)
      try await ASCredentialIdentityStore.shared.replaceCredentialIdentities(identities)
      return identities.count
    #endif
  }

  /// `held` listed in the system's identity store, where the host runs one (`publish`).
  static func list(_ held: Held) {
    #if !targetEnvironment(simulator)
      if let listed = held.identity { ASCredentialIdentityStore.shared.saveCredentialIdentities([listed]) }
    #endif
  }
}

enum Base64URL {
  static func encode(_ data: Data) -> String {
    data.base64EncodedString().replacingOccurrences(of: "+", with: "-")
      .replacingOccurrences(of: "/", with: "_").replacingOccurrences(of: "=", with: "")
  }

  static func decode(_ text: String) -> Data? {
    var base = text.replacingOccurrences(of: "-", with: "+").replacingOccurrences(of: "_", with: "/")
    base += String(repeating: "=", count: (4 - base.count % 4) % 4)
    return Data(base64Encoded: base)
  }
}
