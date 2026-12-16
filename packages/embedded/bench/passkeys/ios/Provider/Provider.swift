import AuthenticationServices
import CryptoKit
import Foundation
import os

/// The bench's credential provider: the system passkey sheet hands it a registration or an
/// assertion for the notes app, and it answers from the shared passkey files (`Passkeys`), with no
/// interface of its own. The notes app's ceremony code is the shipped code throughout.
final class Provider: ASCredentialProviderViewController {
  /// User present, user verified, backup eligible and backed up: a synced passkey's flags.
  private static let synced: UInt8 = 0x01 | 0x04 | 0x08 | 0x10
  private static let attested: UInt8 = 0x40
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
    let authData = Self.authData(held.rpId, Self.synced | Self.attested) + attestedData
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

  override func prepareInterfaceToProvideCredential(for credentialRequest: ASCredentialRequest) {
    log.notice("passkeys provide")
    assert(credentialRequest)
  }

  override func provideCredentialWithoutUserInteraction(for credentialRequest: ASCredentialRequest) {
    log.notice("passkeys provide quietly")
    assert(credentialRequest)
  }

  override func prepareCredentialList(
    for serviceIdentifiers: [ASCredentialServiceIdentifier],
    requestParameters: ASPasskeyCredentialRequestParameters
  ) {
    log.notice("passkeys list \(requestParameters.relyingPartyIdentifier, privacy: .public) allowing \(requestParameters.allowedCredentials.count, privacy: .public)")
    let allowed = Set(requestParameters.allowedCredentials.map(Base64URL.encode))
    let held = Passkeys.all().first {
      $0.rpId == requestParameters.relyingPartyIdentifier && (allowed.isEmpty || allowed.contains($0.id))
    }
    guard let held, let signing = held.signing, let credential = Base64URL.decode(held.id),
      let handle = Base64URL.decode(held.user)
    else { return refuse(.credentialIdentityNotFound) }
    complete(held, signing, credential, handle, requestParameters.clientDataHash)
  }

  private func assert(_ credentialRequest: ASCredentialRequest) {
    guard let request = credentialRequest as? ASPasskeyCredentialRequest,
      let identity = request.credentialIdentity as? ASPasskeyCredentialIdentity,
      let held = Passkeys.find(identity.credentialID), let signing = held.signing,
      let handle = Base64URL.decode(held.user)
    else { return refuse(.credentialIdentityNotFound) }
    complete(held, signing, identity.credentialID, handle, request.clientDataHash)
  }

  private func complete(
    _ held: Passkeys.Held, _ signing: P256.Signing.PrivateKey, _ credential: Data, _ handle: Data,
    _ clientDataHash: Data
  ) {
    let authData = Self.authData(held.rpId, Self.synced)
    guard let signature = try? signing.signature(for: authData + clientDataHash) else { return refuse(.failed) }
    log.notice("passkeys asserted \(held.name, privacy: .public)")
    extensionContext.completeAssertionRequest(
      using: ASPasskeyAssertionCredential(
        userHandle: handle, relyingParty: held.rpId, signature: signature.derRepresentation,
        clientDataHash: clientDataHash, authenticatorData: authData, credentialID: credential))
  }

  override func prepareCredentialList(for serviceIdentifiers: [ASCredentialServiceIdentifier]) {
    log.notice("passkeys list without a request")
    refuse(.credentialIdentityNotFound)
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
