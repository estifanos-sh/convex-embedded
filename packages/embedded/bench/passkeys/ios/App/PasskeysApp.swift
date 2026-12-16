import AuthenticationServices
import SwiftUI
import os

/// The provider's container app: a launch confirms the provider elected by `pluginkit -e use`
/// (`bench/p2p/provider.ts`) is on, then lists every shared passkey in the identity store where
/// the host has one, so the passkey sheet offers the ones another device of the user made. A
/// launch with `--elected` comes after the harness read the election from PlugInKit, so it asks
/// nothing: on an iOS 27.3 simulator the request can wait for good with the provider elected.
@main
struct PasskeysApp: App {
  @State private var said = "turning on"
  private let log = Logger(subsystem: "dev.convex.embedded.passkeys", category: "app")

  /// The process started: `bench/p2p/provider.ts` reads how far a launch got.
  init() { log.notice("passkeys started") }

  var body: some Scene {
    WindowGroup {
      Text(said).accessibilityIdentifier("state").task {
        // A simulator has no identity store service, so its `state()` reads off whatever the
        // setting; the request's own answer says whether the provider is on.
        if !CommandLine.arguments.contains("--elected") {
          log.notice("passkeys asking")
          guard await ASSettingsHelper.requestToTurnOnCredentialProviderExtension() else {
            said = "provider off"
            return log.error("passkeys provider off")
          }
        }
        // On once elected; the listing after it is skipped on a simulator (`Passkeys.publish`).
        said = "on"
        log.notice("passkeys on")
        do {
          guard let count = try await Passkeys.publish() else {
            said = "on, unlisted"
            return log.notice("passkeys unlisted: no identity store on a simulator")
          }
          said = "on, listed \(count)"
          log.notice("passkeys listed \(count, privacy: .public)")
        } catch {
          said = "on, unlisted"
          log.notice("passkeys unlisted: \(error.localizedDescription, privacy: .public)")
        }
      }
    }
  }
}
