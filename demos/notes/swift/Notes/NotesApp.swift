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
  @State private var app = AppModel(client: ConvexClient(deploymentUrl: deploymentUrl), deployed: !deploymentUrl.isEmpty)

  var body: some Scene {
    WindowGroup {
      NotesScreen(app: app)
        .preferredColorScheme(.dark)
        .tint(Theme.primary)
        .task { await Drill.run(app) }
    }
  }
}

/// The Expo demo's palette (`demos/notes/native/src/theme.ts`).
enum Theme {
  static let background = Color(rgb: 0x1e1c1a)
  static let surface = Color(rgb: 0x2a2825)
  static let raised = Color(rgb: 0x3c3a37)
  static let errorBackground = Color(rgb: 0x6b211f)
  static let primary = Color.white
  static let secondary = Color(rgb: 0xb9b1aa)
  static let tertiary = Color(rgb: 0x97908a)
  static let errorText = Color(rgb: 0xffcac1)
  static let border = Color(red: 163 / 255, green: 156 / 255, blue: 148 / 255).opacity(0.3)
  static let accent = Color(red: 63 / 255, green: 82 / 255, blue: 149 / 255)
  static let progress = Color(rgb: 0x63a8f8)
  static let warning = Color(rgb: 0xe6e2a8)
  static let success = Color(rgb: 0xb4ec92)
}

extension Color {
  init(rgb: UInt32) {
    self.init(
      red: Double((rgb >> 16) & 0xff) / 255, green: Double((rgb >> 8) & 0xff) / 255,
      blue: Double(rgb & 0xff) / 255)
  }
}

/// The app's one composition root: the client, the list and search, and each opened note.
@MainActor @Observable
final class AppModel {
  let client: ConvexClient
  let connection: Connection
  let perf = Perf()
  // Each change runs its reaction here, never from a view's `onChange`: SwiftUI compares the
  // value only across the renders it makes, so a change made between two of them (a search the
  // store answered within a millisecond, then cleared) never reached the model.
  var path: [String] = [] {
    didSet { if path != oldValue { pathChanged() } }
  }
  var search = "" {
    didSet { if search != oldValue { searchChanged() } }
  }
  var failure: String?
  private(set) var creating = false
  private(set) var list: Pages<Summary>
  /// The search whose answer the list shows; a newer search replaces it once its first page lands.
  private(set) var found: Pages<Summary>?
  @ObservationIgnored private var searching: Pages<Summary>?
  let pinned: Live<[Summary]>
  /// The note a tap is opening: its reads run while the list stays, and the navigation waits until
  /// they settle, so the note renders once and whole (Principle 4).
  private(set) var opening: NoteModel?
  /// The write whose row the list has yet to show, and when it began.
  @ObservationIgnored private var awaited: (id: String, title: String, since: ContinuousClock.Instant)?
  @ObservationIgnored private var notes: [String: NoteModel] = [:]
  @ObservationIgnored private var listed = false

  static let pageSize = 32.0

  init(client: ConvexClient, deployed: Bool) {
    self.client = client
    connection = Connection(client, deployed: deployed)
    list = Pages(client, "documents:list", numItems: Self.pageSize)
    pinned = Live(client, "local/pins:pinned")
    list.changed = { [weak self] in self?.listChanged() }
    connection.opened = { [weak self] in self?.opened() }
  }

  private func opened() {
    if perf.last(.online) == nil { perf.record(.online, since: perf.launched) }
    reopen()
  }

  /// Holds every failed query again, as the link that may have made it fail comes back.
  func reopen() {
    list.reopen()
    found?.reopen()
    searching?.reopen()
    pinned.reopen()
    opening?.reopen()
    for note in notes.values { note.reopen() }
  }

  /// The rows the list shows: what the search found, else the pinned documents then the rest.
  var rows: [Summary] {
    if let found { return found.results }
    let pins = pinned.value ?? []
    guard !pins.isEmpty else { return list.results }
    let ids = Set(pins.map(\.id))
    return pins + list.results.filter { !ids.contains($0.id) }
  }

  var pinnedIds: Set<String> { Set((pinned.value ?? []).map(\.id)) }

  /// The note `id` names, opened once and held for the rest of the session.
  func note(_ id: String) -> NoteModel {
    if let held = notes[id] { return held }
    let opened = NoteModel(id: id, app: self)
    notes[id] = opened
    return opened
  }

  /// Opens the note `id` names: its reads start now, as the tap that asked for it lands, and it
  /// goes on the stack once they have settled. A note already held goes on at once.
  @discardableResult
  func open(_ id: String) -> NoteModel {
    if let held = notes[id] {
      cancel()
      path.append(id)
      return held
    }
    if let opening, opening.id == id { return opening }
    cancel()
    let opened = NoteModel(id: id, app: self)
    opening = opened
    opened.settled = { [weak self, weak opened] in
      guard let self, let opened, self.opening === opened else { return }
      self.opening = nil
      self.notes[id] = opened
      self.path.append(id)
    }
    opened.update()
    return opened
  }

  /// A tap on a row: opens its note, or, on the row already opening, cancels that.
  func tap(_ id: String) {
    if opening?.id == id { cancel() } else { open(id) }
  }

  /// Lets go of the note a tap is opening, before it reached the stack.
  func cancel() {
    guard let note = opening else { return }
    opening = nil
    Task { await note.close() }
  }

  /// Lets go of the notes off the stack whose row is gone; every other note stays held, so it
  /// opens again at once and offline.
  private func pathChanged() {
    for (id, note) in notes where note.read.value?.isEmpty == true && !path.contains(id) { release(id) }
  }

  /// A held note's row is gone: lets go of its reads once it is off the stack.
  func vanished(_ id: String) {
    if !path.contains(id) { release(id) }
  }

  private func release(_ id: String) {
    guard let note = notes.removeValue(forKey: id) else { return }
    Task { await note.close() }
  }

  private func searchChanged() {
    searching?.close()
    searching = nil
    let query = search.trimmingCharacters(in: .whitespaces)
    guard !query.isEmpty else {
      found?.close()
      found = nil
      return
    }
    let started = ContinuousClock.now
    let pages = Pages<Summary>(client, "documents:search", ["query": query], numItems: Self.pageSize)
    searching = pages
    pages.changed = { [weak self, weak pages] in
      guard let self, let pages, pages === self.searching,
        pages.status != .loadingFirstPage || pages.failure != nil
      else { return }
      self.searching = nil
      self.found?.close()
      self.found = pages
      self.perf.record(.search, since: started)
    }
  }

  func create() async {
    guard !creating else { return }
    creating = true
    failure = nil
    defer { creating = false }
    do {
      let created: Summary = try await client.mutation("documents:write", with: [:])
      open(created.id)
    } catch {
      failure = describe(error)
    }
  }

  func delete(_ id: String) async {
    failure = nil
    if opening?.id == id { cancel() }
    if let note = notes[id] {
      path.removeAll { $0 == id }
      notes[id] = nil
      await note.close()
    }
    do {
      try await client.mutation("documents:del", with: ["id": id])
    } catch {
      failure = describe(error)
    }
  }

  func togglePin(_ id: String) async {
    do {
      let _: Bool = try await client.mutation("local/pins:toggle", with: ["documentId": id])
    } catch {
      failure = describe(error)
    }
  }

  /// A title write began: the list's next answer that shows it times the write's way to the list.
  func titleWritten(_ id: String, _ title: String) {
    awaited = (id, title, .now)
  }

  private func listChanged() {
    if !listed, list.status != .loadingFirstPage {
      listed = true
      perf.record(.list, since: perf.launched)
    }
    guard let awaited,
      list.results.contains(where: { $0.id == awaited.id && $0.title == awaited.title })
    else { return }
    self.awaited = nil
    perf.record(.update, since: awaited.since)
  }
}

/// One opened note: its row, title, body, likes and tags, review status, and revisions.
@MainActor @Observable
final class NoteModel {
  let id: String
  let read: Live<[Summary]>
  let title: Title
  let body: Body
  let meta: Live<Meta?>
  let review: Live<Review?>
  private(set) var revisions: Live<PageResult<Revision>>?
  var revisionsShown = false
  var failure: String?
  /// Whether the note is there to edit: its row and its body both read.
  private(set) var loaded = false
  /// Whether the device holds the note's row.
  private(set) var present = false
  /// Why the note cannot be shown, once its reads say so.
  private(set) var unavailable: String?
  @ObservationIgnored private let client: ConvexClient
  @ObservationIgnored private let opened = ContinuousClock.now
  @ObservationIgnored private var timed = false
  @ObservationIgnored private weak var app: AppModel?
  /// Told once, when the reads first settle: the note loaded, or why it cannot be shown.
  @ObservationIgnored var settled: (() -> Void)?

  struct Meta: Decodable, Equatable {
    @ConvexFloat var likes: Double
    let tags: [String]
  }

  struct Review: Decodable, Equatable {
    let status: String
    let reviewer: String?
  }

  struct Revision: Decodable, Equatable, Identifiable {
    let revId: String
    let origin: String
    let status: String
    @ConvexFloat var createdAt: Double
    let deleted: Bool
    let value: JSON?
    let code: String?
    let data: JSON?

    var id: String { revId }
  }

  init(id: String, app: AppModel) {
    self.id = id
    self.app = app
    let client = app.client
    self.client = client
    read = Live(client, "documents:read", ["id": id])
    title = Title { base, next in
      var args: [String: ConvexEncodable?] = ["id": id, "next": next]
      if let base { args["base"] = base }
      try await client.mutation("documents:editTitle", with: args)
    }
    body = Body(client: client, documentId: id)
    meta = Live(client, "meta:get", ["id": id])
    review = Live(client, "review:get", ["id": id])
    let perf = app.perf
    title.committed = { perf.record(.keystroke, since: $0) }
    body.committed = { perf.record(.keystroke, since: $0) }
    body.sent = { perf.wrote($0, $1) }
    body.timed = { perf.record(.rows, since: $0) }
    body.changed = { [weak self] in self?.update() }
    read.changed = { [weak self] in
      guard let self else { return }
      if let row = self.read.value?.first { self.title.read(row.title) }
      self.update()
    }
  }

  var saving: Bool { title.saving || body.saving }

  var saveFailure: String? { title.failure ?? body.failure }

  func type(_ next: String) {
    title.type(next)
    app?.titleWritten(id, next)
  }

  func like() async { await run("meta:updateLikes", ["id": id, "delta": 1.0]) }

  func tag(_ tag: String, present: Bool) async {
    await run("meta:updateTags", ["id": id, "tag": tag, "present": present])
  }

  func openRevisions() {
    revisions = Live(
      client, "rev:list",
      ["id": id, "paginationOpts": ["numItems": 64.0, "cursor": nil] as [String: ConvexEncodable?]])
  }

  func closeRevisions() {
    revisions?.close()
    revisions = nil
  }

  func savepoint() async {
    await settle()
    let _: Revision? = await call("rev:create", ["id": id])
  }

  func restore(_ revId: String) async {
    await settle()
    let _: Revision? = await call("rev:restore", ["id": id, "revId": revId])
  }

  func settle() async {
    await title.settle()
    await body.settle()
  }

  func reopen() {
    read.reopen()
    body.reopen()
    meta.reopen()
    review.reopen()
    revisions?.reopen()
    update()
  }

  func close() async {
    await settle()
    read.close()
    body.close()
    meta.close()
    review.close()
    closeRevisions()
  }

  /// Keeps `loaded`, `present` and `unavailable` as the reads answer, each assigned only when it
  /// moves, so a title's every answer does not render the screen that shows them.
  func update() {
    let row = read.value.map { !$0.isEmpty }
    let reason =
      read.failure ?? body.readFailure ?? (row == false ? "This document is no longer available." : nil)
    let shown = row == true && body.loaded
    if present != (row == true) { present = row == true }
    if row == false { app?.vanished(id) }
    if unavailable != reason { unavailable = reason }
    if loaded != shown { loaded = shown }
    if shown || reason != nil, let settled {
      self.settled = nil
      settled()
    }
    guard !timed, shown, let app else { return }
    timed = true
    app.perf.record(.open, since: opened)
  }

  private func run(_ name: String, _ args: [String: ConvexEncodable?]) async {
    do {
      if failure != nil { failure = nil }
      try await client.mutation(name, with: args)
    } catch {
      failure = describe(error)
    }
  }

  private func call<T: Decodable>(_ name: String, _ args: [String: ConvexEncodable?]) async -> T? {
    do {
      if failure != nil { failure = nil }
      return try await client.mutation(name, with: args)
    } catch {
      failure = describe(error)
      return nil
    }
  }
}
