import Combine
import ConvexMobile
import CryptoKit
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

  var body: some Scene {
    WindowGroup {
      RootScreen(app: app)
        .tint(Theme.accentBase)
        .onOpenURL { app.opened($0) }
        .task {
          await app.start()
          await Drill.run(app)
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

/// A signed-in name and the token that proves it.
struct Account: Equatable, Sendable {
  let name: String
  let token: String
}

/// The demo's sign-in, as `demos/notes/lib/signin.ts` signs it: a fixed development key pair signs
/// an ES256 token naming whoever the user says they are, so sign-in works offline with no account
/// service. Anyone holding the demo holds the key, so the token proves a name, never an account;
/// end-to-end encryption still holds under it, since a second device of a name is locked until a
/// device of that name approves it.
final class SignIn: AuthProvider, @unchecked Sendable {
  typealias T = Account

  static let issuer = "https://demo.convex-embedded.dev"
  static let audience = "convex-embedded-demo"
  private static let keyId = "demo"
  private static let secret = "0aYELDSi-YdtIPa81QlSg2QKER6Au2eHtvLYnsSweLk"
  private static let lifetime = 24 * 60 * 60
  private static let saved = "dev.convex.embedded.notes.name"

  /// The name the next `login` signs.
  var name = ""

  /// The name this device signed in with last, until it signs out.
  static var remembered: String? { UserDefaults.standard.string(forKey: saved) }

  func login(onIdToken: @Sendable @escaping (String?) -> Void) async throws -> Account {
    let account = try Self.sign(name)
    UserDefaults.standard.set(name, forKey: Self.saved)
    return account
  }

  func loginFromCache(onIdToken: @Sendable @escaping (String?) -> Void) async throws -> Account {
    guard let name = Self.remembered else { throw Failure(message: "Nobody is signed in on this device.") }
    return try Self.sign(name)
  }

  func logout() async throws {
    UserDefaults.standard.removeObject(forKey: Self.saved)
  }

  func extractIdToken(from authResult: Account) -> String { authResult.token }

  private static func sign(_ name: String) throws -> Account {
    let issued = Int(Date().timeIntervalSince1970)
    let header: [String: Any] = ["alg": "ES256", "typ": "JWT", "kid": keyId]
    let claims: [String: Any] = [
      "iss": issuer, "aud": audience, "sub": name.lowercased(), "name": name, "iat": issued,
      "exp": issued + lifetime,
    ]
    let head = encode(try JSONSerialization.data(withJSONObject: header))
    let body = encode(try JSONSerialization.data(withJSONObject: claims))
    let signed = "\(head).\(body)"
    guard let seed = decode(secret) else { throw Failure(message: "The signing key is malformed.") }
    let key = try P256.Signing.PrivateKey(rawRepresentation: seed)
    let signature = try key.signature(for: Data(signed.utf8))
    return Account(name: name, token: "\(signed).\(encode(signature.rawRepresentation))")
  }

  /// Base64url without padding, as a JWT's parts are written.
  private static func encode(_ data: Data) -> String {
    data.base64EncodedString().replacingOccurrences(of: "+", with: "-").replacingOccurrences(of: "/", with: "_")
      .replacingOccurrences(of: "=", with: "")
  }

  private static func decode(_ text: String) -> Data? {
    var base = text.replacingOccurrences(of: "-", with: "+").replacingOccurrences(of: "_", with: "/")
    while base.count % 4 != 0 { base += "=" }
    return Data(base64Encoded: base)
  }
}

/// The app's one composition root: the client, the sign-in, the peer session the client's store
/// shares with this user's other devices, and the signed-in user's workspace.
@MainActor @Observable
final class AppModel {
  enum Auth: Equatable {
    /// Reading whether this device signed in before.
    case restoring
    case signedOut
    case signingIn
    case signedIn(String)
  }

  let client: ConvexClientWithAuth<Account>
  let connection: Connection
  /// Where the web app is served, and so the origin of every invite link this device makes, nil
  /// for a build that names none.
  let site: String?
  /// An invite link opened and not yet answered with Join or Not now, kept through sign-in.
  var invitation: Invitation?
  let perf = Perf()
  private(set) var auth: Auth = .restoring
  private(set) var workspace: Workspace?
  /// Where this device's peer session stands: how many of the user's other devices it links to.
  private(set) var session: SessionState = .closed
  var signInFailure: String?
  @ObservationIgnored private let provider: SignIn
  @ObservationIgnored private var shared: Session?
  @ObservationIgnored private var following: AnyCancellable?

  init(deploymentUrl: String, siteUrl: String) {
    let provider = SignIn()
    self.provider = provider
    site = siteUrl.isEmpty ? nil : siteUrl
    client = ConvexClientWithAuth(deploymentUrl: deploymentUrl, authProvider: provider)
    connection = Connection(client, deployed: !deploymentUrl.isEmpty)
    connection.opened = { [weak self] in self?.workspace?.reopen() }
  }

  /// Opens the session, which costs nothing while no other device of the user is reachable
  /// (docs/spec/sync/peers.yaml, Dialed), then signs in again as the name this device used last.
  func start() async {
    if shared == nil, let opened = try? await Session.open(client) {
      shared = opened
      following = opened.watchState()
        .receive(on: DispatchQueue.main)
        .sink { [weak self] state in
          MainActor.assumeIsolated {
            guard let self, self.session != state else { return }
            self.session = state
          }
        }
    }
    guard auth == .restoring else { return }
    guard SignIn.remembered != nil else {
      auth = .signedOut
      return
    }
    switch await client.loginFromCache() {
    case .success(let account): signedIn(account)
    case .failure: auth = .signedOut
    }
  }

  func opened(_ url: URL) {
    if let invitation = Invitation.decode(url) { self.invitation = invitation }
  }

  func signIn(_ name: String) async {
    let shown = name.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !shown.isEmpty, auth != .signingIn else { return }
    auth = .signingIn
    signInFailure = nil
    provider.name = shown
    switch await client.login() {
    case .success(let account): signedIn(account)
    case .failure(let error):
      signInFailure = describe(error)
      auth = .signedOut
    }
  }

  func signOut() async {
    let closing = workspace
    workspace = nil
    await closing?.close()
    await client.logout()
    auth = .signedOut
  }

  private func signedIn(_ account: Account) {
    auth = .signedIn(account.name)
    workspace = Workspace(app: self, name: account.name)
  }
}
