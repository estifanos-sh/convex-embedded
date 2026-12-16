import SwiftUI

/// The provider's container app, which an app extension needs to be installed. The harness elects
/// the provider with `pluginkit -e use` (`bench/p2p/provider.ts`) and never launches it: on a
/// simulator a launch would change nothing the passkey sheet reads.
@main
struct PasskeysApp: App {
  var body: some Scene {
    WindowGroup { Text("Bench Passkeys") }
  }
}
