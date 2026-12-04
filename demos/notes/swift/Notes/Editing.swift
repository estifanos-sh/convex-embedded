import ConvexMobile
import Foundation
import Observation

/// A page's title as the field shows it, each keystroke written as the edit from what the field
/// showed before (`base`) to what it shows, which the write's handler lays onto the title as its
/// run reads it (`pages:editTitle`), as the web, Expo and Android demos write it
/// (`demos/notes/lib/title.ts`). The device holds no title of its own to lay an edit on: a read can
/// predate a write still landing. A keystroke typed while a write runs is written once that write
/// commits on the device, from the base the first unwritten keystroke was typed over, so writes
/// never overlap and the latest text always lands.
@MainActor @Observable
final class Title {
  private(set) var draft = ""
  private(set) var saving = false
  private(set) var failure: String?
  @ObservationIgnored var committed: ((ContinuousClock.Instant) -> Void)?
  @ObservationIgnored private var desired: (next: String, base: String?, since: ContinuousClock.Instant)?
  /// The base of a write that failed: the draft it was typed over is still unwritten.
  @ObservationIgnored private var failedBase: String??
  @ObservationIgnored private var drain: Task<Void, Never>?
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
    if !saving && failedBase == nil && title != draft { draft = title }
  }

  func retry() {
    write(draft, base: nil)
  }

  /// Returns once every keystroke typed so far is committed or has failed.
  func settle() async {
    await drain?.value
  }

  private func write(_ next: String, base: String?) {
    let from = failedBase ?? base
    failedBase = nil
    if failure != nil { failure = nil }
    desired = (next, desired?.base ?? from, desired?.since ?? .now)
    guard drain == nil else { return }
    saving = true
    drain = Task { [weak self] in await self?.run() }
  }

  private func run() async {
    while let job = desired {
      desired = nil
      do {
        try await edit(job.base, job.next)
        committed?(job.since)
      } catch {
        desired = nil
        failedBase = .some(job.base)
        failure = describe(error)
      }
    }
    drain = nil
    saving = false
  }
}
