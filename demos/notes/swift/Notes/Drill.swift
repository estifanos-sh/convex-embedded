import Observation
import SwiftUI

/// What a launch argument asks the app to do by itself, through the same models a person's taps
/// drive, so a simulator run measures and shows the app without a hand on it:
/// `-drill measure` opens notes, types, searches and logs the latencies `Perf` saw;
/// `-drill edit` opens the second newest note and types into it; `-drill search:<words>` searches;
/// `-drill revisions` takes a savepoint and shows the revisions; `-drill offline` types once the
/// link drops.
@MainActor
enum Drill {
  static func run(_ app: AppModel) async {
    let arguments = ProcessInfo.processInfo.arguments
    guard let at = arguments.firstIndex(of: "-drill"), at + 1 < arguments.count else { return }
    let step = arguments[at + 1]
    await until { app.list.status != .loadingFirstPage }
    if step == "measure" {
      await measure(app)
    } else if step == "edit" {
      await until { app.connection.link == .online }
      await edit(app)
    } else if step == "revisions" {
      guard let first = app.list.results.first else { return }
      let note = app.open(first.id)
      await until { note.loaded }
      await note.savepoint()
      note.revisionsShown = true
    } else if step == "offline" {
      await offline(app)
    } else if step.hasPrefix("search:") {
      app.search = String(step.dropFirst("search:".count))
    }
  }

  private static func measure(_ app: AppModel) async {
    while app.list.results.count < 64, app.list.status == .canLoadMore {
      app.list.loadMore()
      await until { app.list.status != .loadingMore }
    }
    for document in app.list.results.prefix(40) {
      let note = still { app.open(document.id) }
      await until { note.loaded || note.unavailable != nil }
      still { app.path = [] }
    }
    guard let first = app.list.results.first else { return }
    let note = still { app.open(first.id) }
    await until { note.loaded || note.unavailable != nil }
    for character in note.loaded ? " quick brown fox jumps over" : "" {
      note.type(note.title.draft + String(character))
      await note.title.settle()
      await until { app.list.results.first?.title == note.title.draft }
    }
    for character in note.loaded ? "Typed on the device, one keystroke at a time." : "" {
      note.body.edit(note.body.text + String(character))
      await note.body.settle()
    }
    still { app.path = [] }
    for words in ["roadmap", "budget", "meeting", "launch", "review", "notes", "plan", "draft"] {
      app.search = words
      await until { app.found.map { $0.status != .loadingFirstPage || $0.failure != nil } ?? false }
      app.search = ""
      await until { app.found == nil }
    }
    app.perf.report()
  }

  private static func edit(_ app: AppModel) async {
    guard app.list.results.count > 1 else { return }
    let note = app.open(app.list.results[1].id)
    await until { note.loaded }
    for character in " — edited on iPhone" {
      note.type(note.title.draft + String(character))
    }
    note.body.edit(note.body.text + "\nWritten on the device: every keystroke commits to the local store first.")
    await note.settle()
  }

  /// Keeps the newest note open, and once the link drops, types into it offline; the writes sync
  /// when the link returns.
  private static func offline(_ app: AppModel) async {
    guard let first = app.list.results.first else { return }
    let note = app.open(first.id)
    await until { note.loaded }
    await until { app.connection.link == .offline }
    for character in " (offline edit)" {
      note.type(note.title.draft + String(character))
      await note.title.settle()
    }
    note.body.edit(note.body.text + "\nWritten with the deployment down.")
    await note.settle()
  }

  /// Runs `change` without the navigation's animation, so the next step never lands mid-transition.
  @discardableResult
  private static func still<T>(_ change: () -> T) -> T {
    var transaction = Transaction()
    transaction.disablesAnimations = true
    return withTransaction(transaction, change)
  }

  /// Returns once `condition` holds, rechecked each time an observed value it read changes.
  private static func until(_ condition: @escaping @MainActor () -> Bool) async {
    final class Once: @unchecked Sendable {
      var resume: CheckedContinuation<Void, Never>?
      func fire() {
        resume?.resume()
        resume = nil
      }
    }
    while !condition() {
      let once = Once()
      await withCheckedContinuation { (resume: CheckedContinuation<Void, Never>) in
        once.resume = resume
        let held = withObservationTracking(condition) { DispatchQueue.main.async { once.fire() } }
        if held { once.fire() }
      }
    }
  }
}
