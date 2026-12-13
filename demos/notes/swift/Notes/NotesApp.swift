import Combine
import ConvexMobile
import AuthenticationServices
import Security
import SwiftUI

/// A value the build wrote into the bundle from the repository's `.env.local`, empty for none.
private func bundled(_ name: String) -> String {
  Bundle.main.url(forResource: name, withExtension: "txt")
    .flatMap { try? String(contentsOf: $0, encoding: .utf8) }?
    .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
}

@main
struct NotesApp: App {
  @State private var app = AppModel(deploymentUrl: bundled("deployment"), siteUrl: bundled("site"))
  /// What launch arguments ask the app to do, and the reads it holds for the app's life.
  @State private var drill = Drill()

  var body: some Scene {
    WindowGroup {
      RootScreen(app: app)
        .tint(Theme.accentBase)
        .onOpenURL { app.opened($0) }
        .task {
          await app.start()
          await drill.run(app)
        }
    }
  }
}

/// An invite link opened: the text after its `#`, which no server receives.
struct Invitation: Identifiable, Equatable {
  let text: String

  var id: String { text }

  /// The invite a universal link `<site>/join#<text>` carries, nil for any other link.
  static func decode(_ url: URL) -> Invitation? {
    guard url.path == "/join", let text = url.fragment(percentEncoded: false) else { return nil }
    return Invitation(text: text)
  }
}

/// A signed-in Convex Auth user: their id, the name they signed up with, and the access token
/// that proves the session.
struct Account: Equatable, Sendable {
  let user: String
  let name: String
  let token: String
}

/// Convex Auth's username and passkey sign-in (`convex/auth.ts`), its ceremonies this device's:
/// the deployment's `start` mutation says whether the name is new, the system's passkey sheet makes
/// or uses a passkey for the deployment's `RP_ID` (this app's `webcredentials` domain), and the
/// `finish` mutation answers the session. The session is kept in the Keychain, so a launch, and a
/// launch offline, signs in again with no ceremony; a forced fetch refreshes it.
@MainActor
final class SignIn: AuthProvider {
  typealias T = Account

  private let deployment: String
  weak var app: AppModel?

  init(deployment: String) { self.deployment = deployment }

  /// Whether this device holds a session, until it signs out.
  static var remembered: Bool { Minted.read() != nil }

  /// The sign-in `app.auth` asks for: a typed name's ceremony (`entry`), or the assertion of a
  /// passkey chosen in the keyboard bar (`picked`), whose credential names the account.
  func login(onIdToken: @Sendable @escaping (String?) -> Void) async throws -> Account {
    let finished: JSON
    let name: String
    switch app?.auth {
    case .entry(let typed)?:
      name = typed
      let start = try await call("auth:startSignInWithUsernamePasskey", ["username": .string(typed)])
      guard start["success"] == .bool(true), let options = start["options"] else {
        throw Self.refusal(start["userError"])
      }
      if start["step"] == .string("register") {
        let response = try await Ceremony.register(options)
        finished = try await call(
          "auth:finishSignUpWithUsernamePasskey", ["username": .string(typed), "response": response])
      } else {
        finished = try await finish(try await Ceremony.authenticate(options))
      }
    case .picked(let assertion)?:
      finished = try await finish(assertion)
      name = finished["username"]?.string ?? ""
    default:
      throw CancellationError()
    }
    guard finished["status"] == .string("complete"), let session = Minted(finished["tokens"], name: name)
    else { throw Self.refusal(finished["userError"]) }
    session.write()
    return session.account
  }

  /// An AutoFill-assisted assertion on the deployment's challenge bound to no user: open in the
  /// keyboard bar until a passkey is chosen there, which answers its assertion, or the calling task
  /// is cancelled.
  func autofill() async throws -> Assertion {
    let start = try await call("auth:startAutofillSignInWithUsernamePasskey", [:])
    guard let options = start["options"] else {
      throw Failure(message: "The deployment's passkey options are malformed.")
    }
    try Task.checkCancellation()
    return try await Ceremony.authenticate(options, autofill: true)
  }

  /// The session this device holds, refreshed: a rotated session replaces it, a session the
  /// deployment no longer has signs out, and a deployment out of reach keeps the one held, whose
  /// writes wait until a later refresh reaches it.
  func loginFromCache(onIdToken: @Sendable @escaping (String?) -> Void) async throws -> Account {
    guard let held = Minted.read() else { throw Failure(message: "Nobody is signed in on this device.") }
    let answer: JSON
    do {
      answer = try await call("auth:refreshSession", ["refreshToken": .string(held.refreshToken)])
    } catch is URLError {
      return held.account
    }
    guard answer["kind"] == .string("rotated"), let fresh = Minted(answer["tokens"], name: held.name)
    else {
      Minted.clear()
      throw Failure(message: "This device's session ended. Sign in again.")
    }
    fresh.write()
    return fresh.account
  }

  func logout() async throws {
    if let held = Minted.read() {
      _ = try? await call("auth:signOut", ["refreshToken": .string(held.refreshToken)])
    }
    Minted.clear()
  }

  nonisolated func extractIdToken(from authResult: Account) -> String { authResult.token }

  /// The `finish` mutation on an assertion. A passkey the deployment has no account for is reported
  /// to the provider holding it, which stops offering it, as WebAuthn's `signalUnknownCredential`.
  private func finish(_ assertion: Assertion) async throws -> JSON {
    let finished = try await call("auth:finishSignInWithUsernamePasskey", ["response": assertion.response])
    if finished["userError"]?["error"] == .string("UNKNOWN_CREDENTIAL") { await assertion.forget() }
    return finished
  }

  /// A public mutation through the deployment's HTTP API, as Convex Auth's own clients call its
  /// sign-in mutations: they answer before the client's socket holds a token.
  private func call(_ path: String, _ args: [String: JSON]) async throws -> JSON {
    guard let url = URL(string: deployment)?.appending(path: "api/mutation") else {
      throw Failure(message: "This build names no deployment.")
    }
    var request = URLRequest(url: url)
    request.httpMethod = "POST"
    request.setValue("application/json", forHTTPHeaderField: "Content-Type")
    request.httpBody = try JSONEncoder().encode(
      JSON.object(["path": .string(path), "args": .object(args), "format": .string("json")]))
    let (data, _) = try await URLSession.shared.data(for: request)
    let reply = try JSONDecoder().decode(JSON.self, from: data)
    guard reply["status"] == .string("success"), let value = reply["value"] else {
      throw Failure(message: "The server refused the sign-in. Try again.")
    }
    return value
  }

  /// A `userError` as the form takes it: a passkey the deployment has no account for asks for a
  /// new account's name, and every other refusal is said in the web app's words
  /// (demos/notes/lib/passkey.ts), a code it has none for only under Details.
  private static func refusal(_ error: JSON?) -> Error {
    guard case .string(let code)? = error?["error"] else { return Failure.unsaid(code: nil) }
    switch code {
    case "UNKNOWN_CREDENTIAL": return UnknownPasskey()
    case "USERNAME_TOO_SHORT": return Failure(message: "A username has at least \(count(error?["minimumLength"])) characters.")
    case "USERNAME_TOO_LONG": return Failure(message: "A username has at most \(count(error?["maximumLength"])) characters.")
    case "USERNAME_HAS_SURROUNDING_WHITESPACE": return Failure(message: "A username can't start or end with a space.")
    case "USERNAME_HAS_INVALID_CHARACTERS": return Failure(message: "That username has characters a username can't have.")
    case "USERNAME_TAKEN": return Failure(message: "That username was just taken. Try another one.")
    case "CHALLENGE_EXPIRED": return Failure(message: "Signing in took too long. Try again.")
    case "PROTOCOL_ERROR": return Failure(message: "This passkey request couldn't be verified. Try again.")
    default: return Failure.unsaid(code: code)
    }
  }

  private static func count(_ value: JSON?) -> Int {
    if case .number(let count)? = value { Int(count) } else { 0 }
  }
}

/// A passkey's assertion: the response its `finish` mutation takes, and the credential it used.
struct Assertion {
  let rp: String
  let credential: Data
  let response: JSON

  /// Reports the credential as unknown to its provider. The report is advice the provider may act
  /// on, and a failed one leaves the sign-in where it is, so its outcome is not read.
  func forget() async {
    if #available(iOS 26.2, *) {
      try? await ASCredentialDataManager().reportUnknownPublicKeyCredential(
        relyingPartyIdentifier: rp, credentialID: credential)
    } else {
      try? await ASCredentialUpdater().reportUnknownPublicKeyCredential(
        relyingPartyIdentifier: rp, credentialID: credential)
    }
  }
}

/// A passkey chosen in the keyboard bar that the deployment holds no account for: one made against
/// another deployment of the same `RP_ID`, or since deleted from this one.
struct UnknownPasskey: Error {}

/// The session Convex Auth minted, as the Keychain holds it.
private struct Minted: Codable {
  let user: String
  let name: String
  let accessToken: String
  let refreshToken: String

  private static let query: [String: Any] = [
    kSecClass as String: kSecClassGenericPassword,
    kSecAttrService as String: "TrestleInc.Embedded.session",
    kSecAttrAccount as String: "session",
  ]

  init?(_ tokens: JSON?, name: String) {
    guard case .string(let user)? = tokens?["userId"], case .string(let access)? = tokens?["accessToken"],
      case .string(let refresh)? = tokens?["refreshToken"]
    else { return nil }
    self.user = user
    self.name = name
    accessToken = access
    refreshToken = refresh
  }

  var account: Account { Account(user: user, name: name, token: accessToken) }

  static func read() -> Minted? {
    var asked = query
    asked[kSecReturnData as String] = true
    var found: AnyObject?
    guard SecItemCopyMatching(asked as CFDictionary, &found) == errSecSuccess, let data = found as? Data
    else { return nil }
    return try? JSONDecoder().decode(Minted.self, from: data)
  }

  func write() {
    guard let data = try? JSONEncoder().encode(self) else { return }
    Self.clear()
    var item = Self.query
    item[kSecValueData as String] = data
    item[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
    SecItemAdd(item as CFDictionary, nil)
  }

  static func clear() { SecItemDelete(query as CFDictionary) }
}

/// The system passkey sheet, driven by the WebAuthn JSON options a `start` mutation answers and
/// answering the JSON response its `finish` mutation takes (`vRegistrationResponseJSON`,
/// `vAuthenticationResponseJSON` in `@convex-dev/auth`).
@MainActor
private final class Ceremony: NSObject, ASAuthorizationControllerDelegate,
  ASAuthorizationControllerPresentationContextProviding
{
  private var answer: CheckedContinuation<ASAuthorization, Error>?
  private let window: UIWindow

  private init(window: UIWindow) { self.window = window }

  /// The window the sheet shows over: the app's key window.
  private static func shown() throws -> Ceremony {
    let windows = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.flatMap(\.windows)
    guard let window = windows.first(where: \.isKeyWindow) else {
      throw Failure(message: "There is no window to show the passkey sheet in.")
    }
    return Ceremony(window: window)
  }

  static func register(_ options: JSON) async throws -> JSON {
    guard case .string(let rp)? = options["rp"]?["id"], let challenge = bytes(options["challenge"]),
      let user = bytes(options["user"]?["id"]), case .string(let name)? = options["user"]?["name"]
    else { throw Failure(message: "The deployment's passkey options are malformed.") }
    let provider = ASAuthorizationPlatformPublicKeyCredentialProvider(relyingPartyIdentifier: rp)
    let request = provider.createCredentialRegistrationRequest(challenge: challenge, name: name, userID: user)
    request.userVerificationPreference = .required
    if case .array(let excluded)? = options["excludeCredentials"] {
      request.excludedCredentials = excluded.compactMap { bytes($0["id"]) }.map {
        ASAuthorizationPlatformPublicKeyCredentialDescriptor(credentialID: $0)
      }
    }
    guard let made = try await shown().perform(request).credential
      as? ASAuthorizationPlatformPublicKeyCredentialRegistration,
      let attestation = made.rawAttestationObject
    else { throw Failure(message: "The passkey was not made.") }
    let id = text(made.credentialID)
    return .object([
      "id": .string(id), "rawId": .string(id), "type": .string("public-key"),
      "clientExtensionResults": .object([:]),
      "response": .object([
        "clientDataJSON": .string(text(made.rawClientDataJSON)),
        "attestationObject": .string(text(attestation)),
        "transports": .array([.string("internal"), .string("hybrid")]),
      ]),
    ])
  }

  /// A modal assertion, or with `autofill` one the keyboard bar offers over the username field.
  static func authenticate(_ options: JSON, autofill: Bool = false) async throws -> Assertion {
    guard case .string(let rp)? = options["rpId"], let challenge = bytes(options["challenge"]) else {
      throw Failure(message: "The deployment's passkey options are malformed.")
    }
    let provider = ASAuthorizationPlatformPublicKeyCredentialProvider(relyingPartyIdentifier: rp)
    let request = provider.createCredentialAssertionRequest(challenge: challenge)
    request.userVerificationPreference = .required
    if case .array(let allowed)? = options["allowCredentials"] {
      request.allowedCredentials = allowed.compactMap { bytes($0["id"]) }.map {
        ASAuthorizationPlatformPublicKeyCredentialDescriptor(credentialID: $0)
      }
    }
    guard let used = try await shown().perform(request, autofill: autofill).credential
      as? ASAuthorizationPlatformPublicKeyCredentialAssertion
    else { throw Failure(message: "The passkey was not used.") }
    let id = text(used.credentialID)
    var response: [String: JSON] = [
      "clientDataJSON": .string(text(used.rawClientDataJSON)),
      "authenticatorData": .string(text(used.rawAuthenticatorData)),
      "signature": .string(text(used.signature)),
    ]
    if let handle = used.userID, !handle.isEmpty { response["userHandle"] = .string(text(handle)) }
    return Assertion(
      rp: rp, credential: used.credentialID,
      response: .object([
        "id": .string(id), "rawId": .string(id), "type": .string("public-key"),
        "clientExtensionResults": .object([:]), "response": .object(response),
      ]))
  }

  /// Cancelling the calling task cancels the request, which then ends with `canceled`: an
  /// AutoFill-assisted request must end before a modal one starts.
  private func perform(_ request: ASAuthorizationRequest, autofill: Bool = false) async throws -> ASAuthorization {
    let controller = ASAuthorizationController(authorizationRequests: [request])
    controller.delegate = self
    controller.presentationContextProvider = self
    return try await withTaskCancellationHandler {
      try await withCheckedThrowingContinuation { continuation in
        answer = continuation
        if autofill { controller.performAutoFillAssistedRequests() } else { controller.performRequests() }
      }
    } onCancel: {
      Task { @MainActor in controller.cancel() }
    }
  }

  func authorizationController(controller: ASAuthorizationController, didCompleteWithAuthorization authorization: ASAuthorization) {
    answer?.resume(returning: authorization)
    answer = nil
  }

  func authorizationController(controller: ASAuthorizationController, didCompleteWithError error: Error) {
    // The ceremony's own failures carry no code, so each is said, in the words the web and React
    // Native apps give Convex Auth's names for them (demos/notes/lib/passkey.ts).
    let said: String =
      switch (error as? ASAuthorizationError)?.code {
      case .canceled?: "Signing in was cancelled. Try again."
      case .matchedExcludedCredential?: "This device already holds a passkey for this site. Sign in with it instead."
      default: "This passkey request couldn't be verified. Try again."
      }
    answer?.resume(throwing: Failure(message: said))
    answer = nil
  }

  func presentationAnchor(for controller: ASAuthorizationController) -> ASPresentationAnchor { window }

  /// Base64url without padding, as WebAuthn's JSON writes binary.
  private static func text(_ data: Data) -> String {
    data.base64EncodedString().replacingOccurrences(of: "+", with: "-").replacingOccurrences(of: "/", with: "_")
      .replacingOccurrences(of: "=", with: "")
  }

  private static func bytes(_ value: JSON?) -> Data? {
    guard case .string(let text)? = value else { return nil }
    var base = text.replacingOccurrences(of: "-", with: "+").replacingOccurrences(of: "_", with: "/")
    while base.count % 4 != 0 { base += "=" }
    return Data(base64Encoded: base)
  }
}

/// The app's one composition root: the client, the sign-in, the peer session the client's store
/// shares with this user's other devices, and the signed-in user's workspace.
@MainActor @Observable
final class AppModel {
  /// Where sign-in stands. `restore`, `entry` and `picked` wait on a sign-in and end on its answer
  /// only while still the current state; `exit` waits on a sign-out, which a sign-in awaits before
  /// it starts, so it never signs out the user who signed in meanwhile. The sign-in form shows in
  /// `signedOut`, `offered` and `unregistered`, the first two with the last sign-in's failure;
  /// every move out of `offered` cancels its request.
  enum Auth {
    /// Signing in again as the name this device signed in with last.
    case restore
    /// The form with no passkey request open.
    case signedOut(Failure?)
    /// The form with an AutoFill-assisted passkey request open: a passkey chosen in the keyboard
    /// bar signs in with no other step.
    case offered(Task<Void, Never>, Failure?)
    /// Continue with passkey asked for this name: its passkey, or a new account's.
    case entry(String)
    /// A passkey chosen in the keyboard bar, its assertion being verified.
    case picked(Assertion)
    /// The form after a chosen passkey the deployment has no account for: it asks for a new
    /// account's name, with no passkey request open to offer that passkey again.
    case unregistered
    case signedIn(Workspace)
    /// Signing out: the task ends once the workspace closed and the client logged out.
    case exit(Task<Void, Never>)
  }

  let client: ConvexClientWithAuth<Account>
  let connection: Connection
  /// Where the web app is served, and so the origin of every invite link this device makes, nil
  /// for a build that names none.
  let site: String?
  /// An invite link opened and not yet answered with Join or Not now, kept through sign-in.
  var invitation: Invitation?
  let perf = Perf()
  private(set) var auth: Auth = .restore
  /// The signed-in user's workspace, nil while not signed in.
  var workspace: Workspace? {
    if case .signedIn(let workspace) = auth { workspace } else { nil }
  }
  /// Where this device's peer session stands: how many of the user's other devices it links to.
  private(set) var session: SessionState = .closed
  var signInFailure: String? { failure?.message }
  /// The typed code under a sign-in failure the demo has no words for.
  var signInDetail: String? { failure?.detail }
  private var failure: Failure? {
    switch auth {
    case .signedOut(let failure), .offered(_, let failure): failure
    case .restore, .entry, .picked, .unregistered, .signedIn, .exit: nil
    }
  }
  private let provider: SignIn
  private enum Peers {
    case idle, requested
    case watched(Session, AnyCancellable)
  }
  @ObservationIgnored private var peers = Peers.idle

  init(deploymentUrl: String, siteUrl: String) {
    let provider = SignIn(deployment: deploymentUrl)
    self.provider = provider
    site = siteUrl.isEmpty ? nil : siteUrl
    client = ConvexClientWithAuth(
      deploymentUrl: deploymentUrl, authProvider: provider,
      exporter: siteUrl.isEmpty ? nil : Telemetry(site: siteUrl, deployment: deploymentUrl))
    connection = Connection(client, deployed: !deploymentUrl.isEmpty)
    provider.app = self
    connection.opened = { [weak self] in self?.workspace?.reopen() }
  }

  /// Opens the session, which costs nothing while no other device of the user is reachable
  /// (docs/spec/sync/peers.yaml, Dialed), then signs in again as the name this device used last.
  func start() async {
    guard case .idle = peers else { return }
    peers = .requested
    if let opened = try? await Session.open(client) {
      let following = opened.watchState()
        .receive(on: DispatchQueue.main)
        .sink { [weak self] state in
          MainActor.assumeIsolated {
            guard let self, self.session != state else { return }
            self.session = state
          }
        }
      peers = .watched(opened, following)
    } else {
      peers = .idle
    }
    guard case .restore = auth else { return }
    guard SignIn.remembered else {
      auth = .signedOut(nil)
      return
    }
    let result = await client.loginFromCache()
    guard case .restore = auth else { return }
    switch result {
    case .success(let account): auth = .signedIn(Workspace(app: self, user: account.user, name: account.name))
    case .failure: auth = .signedOut(nil)
    }
  }

  /// Opens the form's AutoFill-assisted passkey request, while the form shows with none open.
  func offer() {
    guard case .signedOut(let failure) = auth else { return }
    auth = .offered(Task { await self.autofill() }, failure)
  }

  /// Closes the form's AutoFill-assisted request, as the app leaves the screen: a challenge lives
  /// minutes, so the app opens a fresh one when it comes back (`offer`).
  func withdraw() {
    guard case .offered(let request, let failure) = auth else { return }
    auth = .signedOut(failure)
    request.cancel()
  }

  /// The AutoFill-assisted request's life: a passkey chosen in the keyboard bar signs in, and a
  /// request the system ended leaves the form with none open. A cancelled one changes nothing, as
  /// whoever cancelled it already moved `auth` on.
  private func autofill() async {
    let response: Assertion
    do {
      response = try await provider.autofill()
    } catch {
      guard !Task.isCancelled, case .offered(_, let failure) = auth else { return }
      auth = .signedOut(failure)
      return
    }
    guard !Task.isCancelled, case .offered = auth else { return }
    auth = .picked(response)
    let result = await client.login()
    guard case .picked = auth else { return }
    settle(result)
  }

  func opened(_ url: URL) {
    if let invitation = Invitation.decode(url) { self.invitation = invitation }
  }

  func signIn(_ name: String) async {
    let shown = name.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !shown.isEmpty else { return }
    while case .exit(let done) = auth { await done.value }
    let open: Task<Void, Never>?
    switch auth {
    case .entry, .picked, .exit, .signedIn: return
    case .restore, .signedOut, .unregistered: open = nil
    case .offered(let request, _): open = request
    }
    auth = .entry(shown)
    open?.cancel()
    await open?.value
    guard case .entry(shown) = auth else { return }
    let result = await client.login()
    guard case .entry(shown) = auth else { return }
    settle(result)
  }

  /// Ends a sign-in `auth` still waits on with its answer; a failed one shows on the form, which
  /// opens its AutoFill-assisted request again, and an unknown passkey asks for a new account.
  private func settle(_ result: Result<Account, Error>) {
    switch result {
    case .success(let account):
      auth = .signedIn(Workspace(app: self, user: account.user, name: account.name))
      return
    case .failure(let error) where error is UnknownPasskey:
      auth = .unregistered
      return
    // `loginFromCache` keeps the held session on a `URLError`, so `call` throws it unsaid and only a
    // new sign-in says it.
    case .failure(let error) where error is URLError:
      auth = .signedOut(Failure(message: "You're offline. Sign in once you're back online."))
    case .failure(let error): auth = .signedOut(Failure(error))
    }
    offer()
  }

  /// Signs out: the workspace closes, then the client logs out. A second call awaits the first.
  func signOut() async {
    switch auth {
    case .exit(let done): await done.value
    case .signedIn(let workspace):
      let done = Task {
        await workspace.close()
        await self.client.logout()
        self.auth = .signedOut(nil)
      }
      auth = .exit(done)
      await done.value
    case .restore, .signedOut, .offered, .entry, .picked, .unregistered: break
    }
  }
}
