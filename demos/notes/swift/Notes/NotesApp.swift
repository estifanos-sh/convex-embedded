import ConvexMobile
import SwiftUI

/// The deployment the build wrote into the bundle from the repository's `.env.local`, empty for a
/// device with none.
private let deploymentUrl =
  Bundle.main.url(forResource: "deployment", withExtension: "txt")
  .flatMap { try? String(contentsOf: $0, encoding: .utf8) }?
  .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""

@main
struct NotesApp: App {
  private let client = ConvexClient(deploymentUrl: deploymentUrl)

  var body: some Scene {
    WindowGroup {
      Notes(client: client)
    }
  }
}
