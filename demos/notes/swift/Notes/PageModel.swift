import ConvexEmbedded
import Foundation
import Observation

/// One opened page: its row and meta, its title and body, its revisions and comments. A private
/// page's title and blocks are sealed to its space's members: the client seals each write and
/// opens each read, so the model writes and reads plaintext; a page whose title it cannot open
/// shows as sealed and loads no title to edit.
@MainActor @Observable
final class PageModel {
  let id: PageID
  let space: SpaceModel
  let read: Live<PageRead?>
  let edited: Live<Edited?>
  let title: Title
  let body: Body
  /// The blocks the editor has selected, for the bottom toolbar.
  let selection = Selection()
  var failure: Failure?
  /// The page's newest revision across its row and its blocks' rows (`rev:newest`), held while the
  /// page is: a write whose device run returned resolves on the device, so the deployment's later
  /// refusal of it is kept as a `rejected` revision of the row it wrote, never thrown through its
  /// call (docs/spec/mutations/settlement.yaml, Local).
  let newest: Live<Revision?>
  /// The page's write the deployment refused, while it needs you: its newest revision, while that
  /// is a `rejected` one (demos/notes/lib/refused.ts). A restore or a save of the page lands a
  /// newer one and so clears it.
  var refusal: Revision? { newest.value.flatMap { $0 }.flatMap { $0.refused ? $0 : nil } }
  /// What the page's views show of its row and meta. A title keystroke answers `pages:get` anew
  /// with a new title and `updatedAt`, which the title field alone shows, so the views read this,
  /// assigned only when it differs, never the row.
  struct Head: Equatable {
    let icon: String?
    let trashed: Bool
    /// The title reads as its envelope: this device holds no key to open it
    /// (docs/spec/fields/sealed.yaml, Delivered).
    let sealed: Bool
    let tags: [String]
    let locked: Bool
  }
  /// The page's read as its views show it: loading, the page's head, or why there is no page.
  /// Derived from `read` on each of its changes and assigned only when it differs.
  enum Phase: Equatable {
    case unloaded
    case ready(Head)
    case gone(Failure)
  }
  private(set) var phase: Phase = .unloaded
  var head: Head? { if case .ready(let head) = phase { head } else { nil } }
  /// Who edits this page together while offline, held while the page shows (`show`, `hide`).
  private(set) var together: Together?
  /// The one panel over the page: its history (the inspector on a wide screen, a sheet on a
  /// phone), or a sheet: its comments, its icon or its tags.
  private enum Panel {
    case none
    case history(Live<PageResult<Revision>>)
    case comments(Pages<CommentRow>, draft: Live<String>)
    case icon
    case tags
  }
  /// The sheet over the page, which the page's More menu opens.
  enum Sheet: Identifiable {
    case comments
    case icon
    case tags
    var id: Self { self }
  }
  private var panel: Panel = .none
  var revisions: Live<PageResult<Revision>>? {
    if case .history(let read) = panel { read } else { nil }
  }
  var comments: Pages<CommentRow>? {
    if case .comments(let read, _) = panel { read } else { nil }
  }
  /// This device's unsent comment on the page (`local/comments:draft`), while the comments show.
  var draft: Live<String>? {
    if case .comments(_, let draft) = panel { draft } else { nil }
  }
  var history: Bool {
    get { revisions != nil }
    set {
      guard newValue != history else { return }
      let options: [String: ConvexEncodable?] = ["numItems": Lists.page, "cursor": nil]
      panel = newValue ? .history(Live(client, "rev:list", ["id": id, "paginationOpts": options])) : .none
    }
  }
  var sheet: Sheet? {
    get {
      switch panel {
      case .comments: .comments
      case .icon: .icon
      case .tags: .tags
      case .none, .history: nil
      }
    }
    set {
      guard newValue != sheet else { return }
      switch newValue {
      case .comments?:
        panel = .comments(
          Pages(client, "comments:list", ["page": id], numItems: Lists.page),
          draft: Live(client, "local/comments:draft", ["page": id]))
      case .icon?: panel = .icon
      case .tags?: panel = .tags
      case nil: panel = .none
      }
    }
  }
  @ObservationIgnored private let client: ConvexClient
  @ObservationIgnored private weak var workspace: Workspace?
  /// Follows the page's read into its phase and title.
  @ObservationIgnored private var watch: Task<Void, Never>?

  init(id: PageID, space: SpaceModel, workspace: Workspace) {
    self.id = id
    self.space = space
    self.workspace = workspace
    let client = workspace.client
    self.client = client
    read = Live(client, "pages:get", ["id": id])
    edited = Live(client, "pages:edited", ["id": id])
    newest = Live(client, "rev:newest", ["id": id])
    let spaceId = space.id
    let perf = workspace.app?.perf
    title = Title(perf: perf) { base, next in
      var args: [String: ConvexEncodable?] = ["space": spaceId, "id": id, "title": next]
      if let base { args["base"] = base }
      try await client.mutation("pages:editTitle", with: args)
    }
    body = Body(
      client: client, space: space.id.rawValue, page: id.rawValue, sealed: space.kind == .private, perf: perf)
    let read = self.read
    watch = observing({ _ = read.state }) { [weak self] in
      guard let self else { return }
      let phase = Self.phase(of: self.read.state)
      if phase != self.phase { self.phase = phase }
      guard let name = self.read.value??.page.title.opened else { return }
      if self.title.read(name) { self.body.editor?.lead.render() }
    }
  }

  private static func phase(of state: Live<PageRead?>.State) -> Phase {
    switch state {
    case .unloaded: .unloaded
    case .failed(let failure): .gone(failure)
    case .ready(nil): .gone(Failure(message: "This page is no longer available."))
    case .ready(let answer?):
      .ready(
        Head(
          icon: answer.page.icon,
          trashed: answer.page.trashedAt != nil,
          sealed: answer.page.title.opened == nil,
          tags: answer.meta?.tags ?? [],
          locked: answer.meta?.locked == true))
    }
  }

  var tags: [String] { head?.tags ?? [] }
  var locked: Bool { head?.locked == true }
  var editable: Bool { space.editable && !locked && head?.trashed != true }

  /// Whether the row and the body's first page both answered.
  var loaded: Bool { head != nil && body.loaded }

  /// The failure that keeps the page from showing: its row gone, or a read refused.
  var unavailable: Failure? {
    if case .gone(let failure) = phase { return failure }
    return body.readFailed
  }

  var saveFailure: Failure? { title.failure ?? body.failure }

  func type(_ next: String) { title.type(next) }

  func show() {
    guard together == nil, let workspace else { return }
    together = Together(workspace: workspace, space: space)
  }

  func hide() {
    together?.close()
    together = nil
  }

  func tag(_ tag: String, present: Bool) async {
    await run("pages:tag", ["id": id, "tag": tag, "present": present])
  }

  func lock(_ locked: Bool) async { await run("pages:lock", ["id": id, "locked": locked]) }

  func icon(_ icon: String?) async { await run("pages:update", ["id": id, "icon": icon]) }

  func preview(_ revId: String) -> Live<[SavedBlock]> {
    Live(client, "rev:blocks", ["id": id, "revId": revId])
  }

  func savepoint() async {
    await settle()
    let _: Revision? = await call("rev:create", ["id": id])
  }

  func restore(_ revId: String) async {
    await settle()
    let _: Revision? = await call("rev:restore", ["id": id, "revId": revId])
  }

  /// Adds `text` as a comment; answers whether it was written.
  func comment(_ text: String) async -> Bool {
    let made: CommentRow.ID? = await call("comments:create", ["space": space.id, "page": id, "body": text])
    return made != nil
  }

  /// Keeps `body` as this device's unsent comment on the page; an empty one keeps none.
  func keep(_ body: String) async { await run("local/comments:save", ["page": id, "body": body]) }

  func react(_ comment: CommentRow.ID) async { await run("comments:react", ["id": comment, "delta": 1.0]) }

  func uncomment(_ comment: CommentRow.ID) async { await run("comments:remove", ["id": comment]) }

  func settle() async {
    await title.settle()
    await body.settle()
  }

  func reopen() {
    read.reopen()
    body.reopen()
    newest.reopen()
    revisions?.reopen()
    comments?.reopen()
  }

  func close() async {
    await settle()
    hide()
    watch?.cancel()
    read.close()
    newest.close()
    body.close()
    panel = .none
  }

  private func run(_ name: String, _ args: [String: ConvexEncodable?]) async {
    do {
      if failure != nil { failure = nil }
      try await client.mutation(name, with: args)
    } catch {
      fail(error)
    }
  }

  private func call<T: Decodable>(_ name: String, _ args: [String: ConvexEncodable?]) async -> T? {
    do {
      if failure != nil { failure = nil }
      return try await client.mutation(name, with: args)
    } catch {
      fail(error)
      return nil
    }
  }

  private func fail(_ error: Error) {
    failure = Failure(error)
  }
}
