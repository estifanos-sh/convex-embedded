import ConvexMobile
import Foundation
import Observation

/// One opened page: its row and meta, its title and body, its revisions and comments. A private
/// page's title and blocks are sealed to its space's members: the client seals each write and
/// opens each read, so the model writes and reads plaintext.
@MainActor @Observable
final class PageModel {
  let id: String
  let space: SpaceModel
  let read: Live<PageRead?>
  let edited: Live<Edited?>
  let title: Title
  let body: Body
  /// The blocks the editor has selected, for the bottom toolbar.
  let selection = Selection()
  private(set) var revisions: Live<PageResult<Revision>>?
  /// The body of the savepoint History shows, held while it shows it.
  private(set) var kept: (revId: String, blocks: Live<[SavedBlock]>)?
  private(set) var comments: Pages<CommentRow>?
  var failure: Failure?
  /// The one panel over the page: its history (the inspector on a wide screen, a sheet on a
  /// phone) or its comments.
  enum Panel { case none, history, comments }
  var panel: Panel = .none
  var history: Bool {
    get { panel == .history }
    set { panel = newValue ? .history : panel == .history ? .none : panel }
  }
  var discussing: Bool {
    get { panel == .comments }
    set { panel = newValue ? .comments : panel == .comments ? .none : panel }
  }
  @ObservationIgnored private let client: ConvexClient
  @ObservationIgnored private weak var workspace: Workspace?

  init(id: String, space: SpaceModel, workspace: Workspace) {
    self.id = id
    self.space = space
    self.workspace = workspace
    let client = workspace.client
    self.client = client
    read = Live(client, "pages:get", ["id": id])
    edited = Live(client, "pages:edited", ["id": id])
    let spaceId = space.id
    title =
      space.kind == .private
      ? Title { _, next in
        try await client.mutation("pages:sealTitle", with: ["space": spaceId, "id": id, "sealed": next])
      }
      : Title { base, next in
        var args: [String: ConvexEncodable?] = ["id": id, "title": next]
        if let base { args["base"] = base }
        try await client.mutation("pages:editTitle", with: args)
      }
    body = Body(client: client, space: space.id, page: id, sealed: space.kind == .private)
    let perf = workspace.app?.perf
    title.committed = { perf?.record(.keystroke, since: $0) }
    body.committed = { perf?.record(.keystroke, since: $0) }
    body.sent = { perf?.wrote($0, $1) }
    body.refused = { [weak self] reason in self?.refuse(reason) }
    read.changed = { [weak self] in
      guard let self, let row = self.read.value??.page else { return }
      self.title.read(row.name)
    }
  }

  var row: PageRow? { read.value??.page }
  var meta: MetaRow? { read.value??.meta }
  var locked: Bool { meta?.locked == true }
  var editable: Bool { space.editable && !locked && row?.trashedAt == nil }

  /// Whether the row and the body's first page both answered.
  var loaded: Bool { row != nil && body.loaded }

  /// The failure that keeps the page from showing: its row gone, or a read refused.
  var unavailable: Failure? {
    if let failed = read.failed ?? body.readFailed { return failed }
    if case .ready(nil) = read.state { return Failure(message: "This page is no longer available.") }
    return nil
  }

  var saving: Bool { title.saving || body.saving }
  var saveFailure: Failure? { title.failure ?? body.failure }

  func type(_ next: String) { title.type(next) }

  func tag(_ tag: String, present: Bool) async {
    await run("pages:tag", ["id": id, "tag": tag, "present": present])
  }

  func lock(_ locked: Bool) async { await run("pages:lock", ["id": id, "locked": locked]) }

  func icon(_ icon: String?) async { await run("pages:update", ["id": id, "icon": icon]) }

  func openRevisions() {
    guard revisions == nil else { return }
    revisions = Live(
      client, "rev:list",
      ["id": id, "paginationOpts": ["numItems": 64.0, "cursor": nil] as [String: ConvexEncodable?]])
  }

  func closeRevisions() {
    revisions?.close()
    revisions = nil
    keep(nil)
  }

  /// Holds the blocks one savepoint kept, or none.
  func keep(_ revId: String?) {
    guard kept?.revId != revId else { return }
    kept?.blocks.close()
    kept = revId.map { ($0, Live(client, "rev:blocks", ["id": id, "revId": $0])) }
  }

  func savepoint() async {
    await settle()
    let _: Revision? = await call("rev:create", ["id": id])
  }

  func restore(_ revId: String) async {
    await settle()
    let _: Revision? = await call("rev:restore", ["id": id, "revId": revId])
  }

  func openComments() {
    guard comments == nil else { return }
    comments = Pages(client, "comments:list", ["page": id], numItems: 64)
  }

  func closeComments() {
    comments?.close()
    comments = nil
  }

  func comment(_ text: String) async {
    var args: [String: ConvexEncodable?] = ["space": space.id, "page": id, "body": text]
    if space.kind == .private {
      args["body"] = ""
      args["sealed"] = text
    }
    let _: String? = await call("comments:create", args)
  }

  func react(_ comment: String) async { await run("comments:react", ["id": comment, "delta": 1.0]) }

  func uncomment(_ comment: String) async { await run("comments:remove", ["id": comment]) }

  func settle() async {
    await title.settle()
    await body.settle()
  }

  func reopen() {
    read.reopen()
    body.reopen()
    revisions?.reopen()
    comments?.reopen()
  }

  func close() async {
    await settle()
    read.close()
    body.close()
    closeRevisions()
    closeComments()
  }

  private func refuse(_ reason: String) {
    workspace?.refused = Refused(page: id, title: row?.shown ?? "Untitled", reason: reason)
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
    let failed = Failure(error)
    if failed.code == .rejected { refuse(failed.message) } else { failure = failed }
  }
}
