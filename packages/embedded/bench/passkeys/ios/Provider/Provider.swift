import AuthenticationServices
import CryptoKit
import Foundation
import os

/// The bench's credential provider: the system passkey sheet hands it the notes app's registration,
/// and it writes the passkey to the shared passkey files (`Passkeys`), with no interface of its
/// own. No simulator asserts a passkey (`bench/p2p.ts`): a relaunch signs in from the session the
/// app holds. The notes app's ceremony code is the shipped code throughout.
final class Provider: ASCredentialProviderViewController {
  /// User present, user verified, backup eligible and backed up, and attested credential data: a
  /// synced passkey's registration flags.
  private static let registered: UInt8 = 0x01 | 0x04 | 0x08 | 0x10 | 0x40
  private let log = Logger(subsystem: "dev.convex.embedded.passkeys", category: "provider")

  override func prepareInterface(forPasskeyRegistration registrationRequest: ASCredentialRequest) {
    log.notice("passkeys register asked")
    guard let request = registrationRequest as? ASPasskeyCredentialRequest,
      let identity = request.credentialIdentity as? ASPasskeyCredentialIdentity
    else { return refuse(.failed) }
    // iOS can hand one ceremony to the provider several times (three within 15 ms on iOS 27.3), and
    // only one answer reaches the app: so the passkey is the ceremony's, derived from its client
    // data hash, and every call writes the same one the deployment stores.
    let seed = { (label: String) in Data(SHA256.hash(data: request.clientDataHash + Data(label.utf8))) }
    guard let key = try? P256.Signing.PrivateKey(rawRepresentation: seed("key")) else { return refuse(.failed) }
    let credential = seed("credential").prefix(16)
    let point = key.publicKey.rawRepresentation
    let held = Passkeys.Held(
      id: Base64URL.encode(credential), user: Base64URL.encode(identity.userHandle),
      name: identity.userName, rpId: identity.relyingPartyIdentifier,
      key: .init(
        x: Base64URL.encode(point.prefix(32)), y: Base64URL.encode(point.suffix(32)),
        d: Base64URL.encode(key.rawRepresentation)))
    do { try Passkeys.write(held) } catch { return refuse(.failed) }
    let cose = CBOR.map([
      (.int(1), .int(2)), (.int(3), .int(-7)), (.int(-1), .int(1)),
      (.int(-2), .bytes(point.prefix(32))), (.int(-3), .bytes(point.suffix(32))),
    ])
    var attestedData = Data(count: 16)
    attestedData.append(contentsOf: [UInt8(credential.count >> 8), UInt8(credential.count & 0xff)])
    attestedData.append(credential)
    attestedData.append(cose.encoded)
    let authData = Self.authData(held.rpId, Self.registered) + attestedData
    let attestation = CBOR.map([
      (.text("fmt"), .text("none")), (.text("attStmt"), .map([])), (.text("authData"), .bytes(authData)),
    ])
    extensionContext.completeRegistrationRequest(
      using: ASPasskeyRegistrationCredential(
        relyingParty: held.rpId, clientDataHash: request.clientDataHash, credentialID: credential,
        attestationObject: attestation.encoded))
    // `bench/p2p/provider.ts` ends the sign-up sheet's answer on this line.
    log.notice("passkeys registered \(held.name, privacy: .public)")
  }

  private func refuse(_ code: ASExtensionError.Code) {
    log.error("passkeys refused \(code.rawValue, privacy: .public)")
    extensionContext.cancelRequest(withError: NSError(domain: ASExtensionErrorDomain, code: code.rawValue))
  }

  /// The relying party's hash, the flags and a zero counter: a synced passkey keeps no counter.
  private static func authData(_ rpId: String, _ flags: UInt8) -> Data {
    Data(SHA256.hash(data: Data(rpId.utf8))) + Data([flags, 0, 0, 0, 0])
  }
}

/// The CBOR (RFC 8949) of the few kinds an attestation object holds.
indirect enum CBOR {
  case int(Int)
  case text(String)
  case bytes(Data)
  case map([(CBOR, CBOR)])

  var encoded: Data {
    switch self {
    case .int(let value): value >= 0 ? Self.head(0, value) : Self.head(1, -1 - value)
    case .text(let value): Self.head(3, value.utf8.count) + Data(value.utf8)
    case .bytes(let value): Self.head(2, value.count) + value
    case .map(let entries): entries.reduce(Self.head(5, entries.count)) { $0 + $1.0.encoded + $1.1.encoded }
    }
  }

  private static func head(_ major: Int, _ length: Int) -> Data {
    let top = UInt8(major << 5)
    if length < 24 { return Data([top | UInt8(length)]) }
    if length < 0x100 { return Data([top | 24, UInt8(length)]) }
    return Data([top | 25, UInt8(length >> 8), UInt8(length & 0xff)])
  }
}
