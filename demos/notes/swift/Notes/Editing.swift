import ConvexMobile
import Foundation
import Observation

/// A page's title as the field shows it, each keystroke written as the edit from what the field
/// showed before (`base`) to what it shows, which the write's handler lays onto the title as its
/// run reads it (`pages:editTitle`), as the web, Expo and Android demos write it
/// (`demos/notes/lib/title.ts`). The device holds no title of its own to lay an edit on: a read can
/// predate a write still landing. Each keystroke is handed to the client as it is typed, never
/// held behind a write still running: the client runs a device's writes in the order they were
/// made and keeps each from its call (docs/spec/principles.yaml, NoLoss).
@MainActor @Observable
final class Title {
  private(set) var draft = ""
  private(set) var saving = false
  private(set) var failure: String?
  @ObservationIgnored var committed: ((ContinuousClock.Instant) -> Void)?
  /// Told when a read changed the draft.
  @ObservationIgnored var changed: (() -> Void)?
  /// The writes still to resolve.
  @ObservationIgnored private var writes = 0
  /// Ends once every write handed over so far has resolved.
  @ObservationIgnored private var written: Task<Void, Never>?
  /// The base of a write that failed: the draft it was typed over is still unwritten.
  @ObservationIgnored private var failedBase: String??
  @ObservationIgnored private let edit: (_ base: String?, _ next: String) async throws -> Void

  init(edit: @escaping (_ base: String?, _ next: String) async throws -> Void) {
    self.edit = edit
  }

  /// A keystroke: the field now shows `next`.
  func type(_ next: String) {
    guard next != draft else { return }
    let base = draft
    draft = next
    write(next, base: base)
  }

  /// A read of the title, shown unless a typed value is still to be written.
  func read(_ title: String) {
    guard !saving, failedBase == nil, title != draft else { return }
    draft = title
    changed?()
  }

  func retry() {
    write(draft, base: nil)
  }

  /// Returns once every keystroke typed so far is committed or has failed.
  func settle() async {
    await written?.value
  }

  private func write(_ next: String, base: String?) {
    let from = failedBase ?? base
    failedBase = nil
    if failure != nil { failure = nil }
    writes += 1
    saving = true
    let since = ContinuousClock.now
    let call = Task { [edit] in try await edit(from, next) }
    let before = written
    written = Task { [weak self] in
      let outcome = await call.result
      await before?.value
      guard let self else { return }
      writes -= 1
      switch outcome {
      case .success: committed?(since)
      case .failure(let error):
        if failedBase == nil { failedBase = .some(from) }
        failure = describe(error)
      }
      if writes == 0 { saving = false }
    }
  }
}
