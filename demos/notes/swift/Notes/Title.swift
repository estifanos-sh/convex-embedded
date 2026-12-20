import ConvexEmbedded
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
  /// Where this field's writes stand. Every write has a serial; a write's edit holds every edit
  /// typed since write `since`: its own or, sent while a write failed, that failed write's on.
  private enum Write: Equatable {
    case settled
    /// `writes` still to resolve, of which `newest` was sent last and holds every edit since `since`.
    case sent(writes: Int, newest: Int, since: Int)
    /// A write failed: the draft typed over `base`, from write `since` on, is still unwritten,
    /// whatever the `writes` still to resolve answer, until the next write carries it.
    case failed(base: String?, since: Int, failure: Failure, writes: Int)
  }

  private(set) var draft = ""
  private var write: Write = .settled
  var failure: Failure? {
    if case .failed(_, _, let failure, _) = write { failure } else { nil }
  }
  /// How many reads moved the draft, which the bench's retitle drill reports.
  @ObservationIgnored private(set) var moves = 0
  @ObservationIgnored private var serial = 0
  /// Ends once every write handed over so far has resolved.
  @ObservationIgnored private var written: Task<Void, Never>?
  @ObservationIgnored private let edit: @MainActor (_ base: String?, _ next: String) async throws -> Void
  /// Times each keystroke from its typing to its commit, in a Bench build.
  @ObservationIgnored private let perf: Perf?

  init(perf: Perf? = nil, edit: @escaping @MainActor (_ base: String?, _ next: String) async throws -> Void) {
    self.perf = perf
    self.edit = edit
  }

  /// A keystroke: the field now shows `next`.
  func type(_ next: String) {
    guard next != draft else { return }
    let base = draft
    draft = next
    send(next, base: base)
  }

  /// A read of the title, taken as the draft unless a write failed: every read is handed after the
  /// writes already made, each keystroke's call made before `type` returns
  /// (docs/spec/queries/watches.yaml, Taken), and a failed draft is kept until written again
  /// (docs/spec/principles.yaml, NoLoss).
  /// Returns whether it moved the draft, which its field then shows.
  @discardableResult
  func read(_ title: String) -> Bool {
    if case .failed = write { return false }
    guard title != draft else { return false }
    draft = title
    moves += 1
    return true
  }

  /// Writes the draft again after a write failed; nothing otherwise.
  func retry() {
    if case .failed = write { send(draft, base: nil) }
  }

  /// Returns once every keystroke typed so far is committed or has failed.
  func settle() async {
    await written?.value
  }

  private func send(_ next: String, base: String?) {
    serial += 1
    let sent = serial
    let from: String?
    let since: Int
    switch write {
    case .settled:
      write = .sent(writes: 1, newest: sent, since: sent)
      (from, since) = (base, sent)
    case .sent(let writes, _, _):
      write = .sent(writes: writes + 1, newest: sent, since: sent)
      (from, since) = (base, sent)
    case .failed(let failed, let at, _, let writes):
      write = .sent(writes: writes + 1, newest: sent, since: at)
      (from, since) = (failed, at)
    }
    let started = ContinuousClock.now
    // The call is made before `send` returns, as Kotlin's `UNDISPATCHED` launch makes it
    // (docs/spec/runtime/swift.yaml, Routed).
    let call = Task.immediate { [edit] in try await edit(from, next) }
    let before = written
    written = Task { [weak self] in
      let outcome = await call.result
      await before?.value
      guard let self else { return }
      var error: Error?
      if case .failure(let failed) = outcome { error = failed }
      write = Title.answered(write, sent, since, from, error)
      if error == nil { perf?.record(.keystroke, since: started) }
    }
  }

  /// `now` once write `serial`, holding the edits since `since` from `from`, is answered. A failure
  /// leaves the draft unwritten unless a newer write already holds every edit it held.
  private static func answered(
    _ now: Write, _ serial: Int, _ since: Int, _ from: String?, _ error: Error?
  ) -> Write {
    switch now {
    case .settled:
      return now
    case .failed(let base, let at, let failure, let writes):
      return .failed(base: base, since: at, failure: error.map(Failure.init) ?? failure, writes: writes - 1)
    case .sent(let writes, let newest, let held):
      if let error, newest == serial || held > since {
        return .failed(base: from, since: since, failure: Failure(error), writes: writes - 1)
      }
      return writes == 1 ? .settled : .sent(writes: writes - 1, newest: newest, since: held)
    }
  }
}
