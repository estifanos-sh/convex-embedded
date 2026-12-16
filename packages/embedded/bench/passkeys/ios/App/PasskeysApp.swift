import AuthenticationServices
import SwiftUI
import os

/// The provider's container app: a launch confirms the provider elected by `pluginkit -e use`
/// (`bench/p2p/provider.ts`) is on, then lists every shared passkey in the identity store where
/// the host has one, so the passkey sheet offers the ones another device of the user made.
@main
struct PasskeysApp: App {
  @State private var said = "turning on"
  private let log = Logger(subsystem: "dev.convex.embedded.passkeys", category: "app")

  /// The process started: `bench/p2p/provider.ts` reads how far a launch got.
  init() { log.notice("passkeys started") }

  var body: some Scene {
    WindowGroup {
      Text(said).accessibilityIdentifier("state").task {
        log.notice("passkeys asking")
        // A simulator has no identity store service, so its `state()` reads off whatever the
        // setting; the request's own answer says whether the provider is on.
        guard await ASSettingsHelper.requestToTurnOnCredentialProviderExtension() else {
          said = "provider off"
          return log.error("passkeys provider off")
        }
        do {
          let count = try await Passkeys.publish()
          said = "on, listed \(count)"
          log.notice("passkeys on, listed \(count, privacy: .public)")
        } catch {
          said = "on, unlisted"
          log.notice("passkeys on, unlisted: \(error.localizedDescription, privacy: .public)")
        }
      }
    }
  }
}
