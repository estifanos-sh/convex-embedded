import ConvexEmbedded
import Foundation
import Observation

/// Where the detail shows, or the compact stack pushes.
enum Route: Hashable {
  case space(SpaceID)
  /// A page and the space it was opened in, as the React Native and Android routes carry it.
  case page(PageID, SpaceID)
  case trash
  case settings
  case devices
}

/// The sheet over the workspace.
enum Sheet: Identifiable, Hashable {
  case newSpace
  case share(SpaceID)
  case search(String)
  case scan(Purpose)
  /// Another device's request, read: the approval, as the scanner shows it after a scan.
  case approve(String)

  var id: Self { self }
}

/// What a scan is for: a locked device's link or recovery code, another device's request, a
/// person's fingerprint, or an invite link, which opens as an opened link does. `keys.unlock`
/// decides what any other text does (docs/spec/sync/keys.yaml, Unlock); this only tells the
/// scanner what to say.
enum Purpose: String, Equatable {
  case unlock
  case add
  case verify
  case join
}

/// The signed-in user's workspace: their spaces, each space's page tree, this device's favorites
/// and recent pages, the device's keys, and each page a route shows.
@MainActor @Observable
final class Workspace {
  /// The signed-in Convex Auth user, as a `members` row names them.
  let user: String
  let name: String
  let client: ConvexClient
  /// Held for the workspace's life, as the web, React Native and terminal apps hold it: it puts the
  /// caller's `people` row on the device, so every handler naming the caller (`caller()`) runs here,
  /// online and offline (docs/spec/sync/pages.yaml, Unreturned).
  let me: Live<Person?>
  /// The caller's spaces, a page at a time (`spaces:list`).
  let spaces: Pages<SpaceEntry>
  let pins: Pages<PageRow>
  let recent: Pages<Visit>
  /// The calls the deployment refused once no caller was left to hear them (`rev:unsaved`).
  let unsaved: Pages<UnsavedCall>
  let keys: Live<KeysState>
  let devices: Live<[DeviceRow]>
  /// The page, trash or settings the wide layout's detail shows.
  var detail: Route? { path.last }
  /// The compact layout's stack above the sidebar.
  var path: [Route] = []
  var sheet: Sheet?
  var failure: Failure?
  /// Each listed space's model, made the first time a read of the list names it.
  @ObservationIgnored private var models: [SpaceID: SpaceModel] = [:]
  /// A space a route names that the loaded pages of the list don't (`spaces:get`), such as one
  /// just joined, which the list answers last.
  @ObservationIgnored private var named: [SpaceID: Live<SpaceEntry>] = [:]
  @ObservationIgnored private(set) weak var app: AppModel?
  /// Follows the favorites into `pinned`, the recent pages into `newest`, and the path into `opened`.
  @ObservationIgnored private var watches: [Task<Void, Never>] = []
  /// The pages the path shows, each closed once no route names it: a page opened again offline
  /// reads what the store holds (docs/spec/sync/pages.yaml, Held).
  private var opened: [PageID: PageModel] = [:]
  /// Each recent page's newest revision (`rev:newest`): a write whose device run returned resolves
  /// on the device, so the deployment's later refusal of it is kept as a `rejected` revision, never
  /// thrown through its call (docs/spec/mutations/settlement.yaml, Local).
  private var newest: [PageID: Live<Revision?>] = [:]
  /// A recent page whose write the deployment refused, while it needs you: its newest revision,
  /// while that is a `rejected` one (demos/notes/lib/refused.ts).
  var refused: (page: PageRow, refusal: Revision)? {
    for visit in recent.results {
      if let revision = newest[visit.page.id]?.value.flatMap({ $0 }), revision.refused {
        return (visit.page, revision)
      }
    }
    return nil
  }

  init(app: AppModel, user: String, name: String) {
    self.app = app
    self.user = user
    self.name = name
    client = app.client
    me = Live(client, "people:me")
    spaces = Pages(client, "spaces:list", numItems: Lists.page)
    pins = Pages(client, "local/pins:pinned", numItems: Lists.page)
    recent = Pages(client, "local/recent:list", numItems: 8)
    unsaved = Pages(client, "rev:unsaved", numItems: Lists.page)
    keys = Live(client, "_embedded/keys:state")
    devices = Live(client, "_embedded/keys:devices")
    let pins = self.pins
    let recent = self.recent
    watches = [
      observing({ _ = pins.results }) { [weak self] in
        guard let self else { return }
        let pinned = Set(self.pins.results.map(\.id))
        if pinned != self.pinned { self.pinned = pinned }
      },
      observing({ _ = recent.results }) { [weak self] in self?.follow() },
      observing({ [weak self] in _ = self?.path }) { [weak self] in self?.prune() },
    ]
  }

  /// The spaces the list has loaded, in the order it answered them, in the same turn it lands.
  var ordered: [SpaceModel] { spaces.results.map(model) }

  /// The favorites' ids, assigned only when they change: a title keystroke answers the favorites
  /// anew with the page's new title, which every tree row reading this would otherwise re-run on.
  private(set) var pinned: Set<PageID> = []


  /// The device's lock as the screens read it, nil while the keys load.
  var lock: KeysState.Kind? { keys.value?.kind }

  private func model(_ entry: SpaceEntry) -> SpaceModel {
    if let held = models[entry.id] { return held }
    let made = SpaceModel(entry, workspace: self)
    models[entry.id] = made
    return made
  }

  func space(_ id: SpaceID) -> SpaceModel? {
    if let held = models[id] { return held }
    if let listed = spaces.results.first(where: { $0.id == id }) { return model(listed) }
    if named[id] == nil { named[id] = Live(client, "spaces:get", ["id": id]) }
    return named[id]?.value.map(model)
  }

  /// The page `id` names, opened while a route on the path names it.
  func page(_ id: PageID, in space: SpaceModel) -> PageModel {
    if let held = opened[id] { return held }
    let page = PageModel(id: id, space: space, workspace: self)
    opened[id] = page
    return page
  }

  /// Reads the newest revision of each recent page, and closes the reads of pages no longer recent.
  private func follow() {
    let ids = Set(recent.results.map(\.page.id))
    for (id, read) in newest where !ids.contains(id) {
      read.close()
      newest[id] = nil
    }
    for id in ids where newest[id] == nil { newest[id] = Live(client, "rev:newest", ["id": id]) }
  }

  /// Closes each opened page no route on the path names, its pending writes settled first.
  private func prune() {
    let shown = Set(path.compactMap { route -> PageID? in
      if case .page(let id, _) = route { id } else { nil }
    })
    for (id, page) in opened where !shown.contains(id) {
      opened[id] = nil
      Task { await page.close() }
    }
  }

  /// The page a route names, once its space is listed.
  func page(_ id: PageID, in space: SpaceID) -> PageModel? {
    self.space(space).map { page(id, in: $0) }
  }

  /// Shows `route` in the detail, or pushed on the compact stack over home.
  func show(_ route: Route) {
    path = [route]
    if case .page(let id, _) = route { visit(id) }
  }

  /// Pushes a page over the one shown, on the compact stack, as a subpage link does.
  func push(_ route: Route) {
    path.append(route)
    if case .page(let id, _) = route { visit(id) }
  }

  private func visit(_ id: PageID) {
    let at = Date().timeIntervalSince1970 * 1000
    Task { await run("local/recent:visit", ["page": id, "at": at]) }
  }

  func toggleFavorite(_ page: PageID) async {
    do {
      let _: Bool = try await client.mutation("local/pins:toggle", with: ["page": page])
    } catch {
      failure = Failure(error)
    }
  }

  /// A new space named `title`, the caller its owner, holding no page, nil when refused. A
  /// private space's name is sealed to the space the call makes (docs/spec/fields/sealed.yaml,
  /// Call).
  func create(_ kind: SpaceKind, title: String) async -> SpaceID? {
    do {
      return try await client.mutation("spaces:create", with: ["kind": kind.rawValue, "name": title])
    } catch {
      failure = Failure(error)
      return nil
    }
  }

  /// A new page in `space` under `parent`, opened.
  func create(in space: SpaceModel, under parent: PageID?) async {
    let args: [String: ConvexEncodable?] = ["space": space.id, "parent": parent, "after": nil, "title": ""]
    do {
      let made: PageID = try await client.mutation("pages:create", with: args)
      if let parent { space.expanded.insert(parent) }
      show(.page(made, space.id))
    } catch {
      failure = Failure(error)
    }
  }

  /// Removes a call `unsaved` lists, once its person has read it (`rev:dismiss`).
  func dismiss(_ call: UnsavedCall) async {
    await run("rev:dismiss", ["revId": call.revId])
  }

  func trash(_ page: PageID) async {
    path.removeAll { if case .page(page, _) = $0 { true } else { false } }
    await run("pages:trash", ["id": page])
  }

  /// Deletes `space` for everyone in it when this account owns it (`spaces:remove`), or leaves it
  /// (`members:remove` of its own membership), first closing whatever of it is shown.
  func end(_ space: SpaceModel) async {
    if sheet == .share(space.id) { sheet = nil }
    let shown: (Route) -> Bool = { route in
      switch route {
      case .space(let id): id == space.id
      case .page(_, let id): id == space.id
      default: false
      }
    }
    path.removeAll(where: shown)
    if space.role == .owner {
      await run("spaces:remove", ["id": space.id])
    } else {
      await run("members:remove", ["id": space.membership.id])
    }
  }

  func restore(_ page: PageID) async { await run("pages:restore", ["id": page]) }

  func purge(_ page: PageID) async { await run("pages:purge", ["id": page]) }

  /// A reorder in a space's page list: `page` dropped `place` `target`, before or after it among
  /// its siblings; nothing when the drop would put a page beneath itself.
  func move(_ page: PageID, onto target: TreeRow, _ place: Drop) async {
    if page == target.id || target.above.contains(page) { return }
    let after = place == .after ? target.id : target.previous
    if after == page { return }
    await run("pages:move", ["id": page, "parent": target.parent, "after": after])
  }

  /// Takes a page to its space's top level, first.
  func lift(_ page: PageID) async {
    await run("pages:move", ["id": page, "parent": nil, "after": nil])
  }

  /// A scanned or typed code, given to `keys.unlock`, which decides what it does: a link or
  /// recovery code unlocks a locked device, another device's request adds it, a recovery code on an
  /// unlocked device confirms it, and a person's fingerprint pins their account.
  /// Answers its refusal as a screen shows it: a code `keys.unlock` doesn't take is one for
  /// another account, or mistyped.
  func unlocking(_ value: String) async -> Failure? {
    do {
      try await client.mutation("_embedded/keys:unlock", with: ["value": value])
      return nil
    } catch {
      let failure = Failure(error)
      guard failure.code == .invalidArgument else { return failure }
      return .said("That code isn't for this account. Check it and try again.", code: failure.code?.rawValue)
    }
  }

  /// `unlocking`'s refusal as the drill logs it.
  func unlock(_ value: String) async -> String? {
    await unlocking(value)?.message
  }

  func remove(device: String) async {
    await run("_embedded/keys:remove", ["device": device])
  }

  /// Mints an invite to `space` and writes the application's row of it, which whoever opens the
  /// link first joins by as `role` (docs/spec/sync/keys.yaml, Invited): the library's share sheet
  /// carries the link `<site>/join#<text>`, and the token `keys.invite` answers keys the row.
  /// Answers that link, which `keys.invite` answers beside the token, for a code to scan.
  func invite(_ space: SpaceID, as role: Role, site: String) async throws -> String {
    let invite: Invite = try await client.mutation(
      "_embedded/keys:invite", with: ["audience": space, "url": "\(site)/join"])
    try await client.mutation(
      "invites:create", with: ["space": space, "token": invite.token, "role": role.rawValue])
    return invite.link
  }

  /// Files the join an invite's text names (`keys.unlock`), answering the token its row is read
  /// by; nil for a text that is no invite.
  func open(invite text: String) async throws -> Unlocked? {
    try await client.mutation("_embedded/keys:unlock", with: ["value": text])
  }

  /// Joins the space the invite `token` names (`spaces.join`), answering the space.
  func join(_ token: String) async throws -> SpaceID {
    try await client.mutation("spaces:join", with: ["token": token])
  }

  func run(_ name: String, _ args: [String: ConvexEncodable?]) async {
    do {
      try await client.mutation(name, with: args)
    } catch {
      failure = Failure(error)
    }
  }

  /// Holds every failed query again, as the link that may have made it fail comes back.
  func reopen() {
    spaces.reopen()
    pins.reopen()
    recent.reopen()
    unsaved.reopen()
    keys.reopen()
    devices.reopen()
    for read in named.values { read.reopen() }
    for read in newest.values { read.reopen() }
    for model in models.values { model.reopen() }
    for page in opened.values { page.reopen() }
  }

  func close() async {
    for watch in watches { watch.cancel() }
    me.close()
    spaces.close()
    for read in named.values { read.close() }
    named = [:]
    pins.close()
    recent.close()
    unsaved.close()
    for read in newest.values { read.close() }
    newest = [:]
    keys.close()
    devices.close()
    for model in models.values { model.close() }
    for page in opened.values { await page.close() }
    opened = [:]
  }
}

/// One space: its row, its pages a page at a time, and the levels of its tree the sidebar opened.
@MainActor @Observable
final class SpaceModel: Identifiable {
  let id: SpaceID
  /// The space's row as the read that made the model answered it, kept for once it leaves.
  private let first: SpaceEntry
  /// The space's row as `spaces:get` answers it now, whether or not a loaded page of the list holds it.
  let row: Live<SpaceEntry>
  /// The pages whose subpages the tree shows.
  var expanded: Set<PageID> = []
  @ObservationIgnored private weak var workspace: Workspace?
  @ObservationIgnored private let client: ConvexClient
  @ObservationIgnored private var listed: Pages<PageRow>?
  @ObservationIgnored private var levels: [PageID?: Pages<PageRow>] = [:]
  /// Follows `row` to seat the caller once it answers them unseated (`spaces.ts`, `seat`).
  @ObservationIgnored private var seating: Task<Void, Never>?

  init(_ entry: SpaceEntry, workspace: Workspace) {
    id = entry.id
    first = entry
    self.workspace = workspace
    client = workspace.client
    let row = Live<SpaceEntry>(workspace.client, "spaces:get", ["id": entry.id])
    self.row = row
    seating = observing({ _ = row.state }) { [weak self] in
      guard let self, row.value?.seated == false else { return }
      self.seating?.cancel()
      self.seating = nil
      Task { await self.workspace?.run("spaces:seat", ["space": self.id]) }
    }
  }

  /// The space's pages outside Trash, the last edited first (`pages:list`), held from the first
  /// read of them.
  var pages: Pages<PageRow> {
    if let listed { return listed }
    let made = Pages<PageRow>(client, "pages:list", ["space": id], numItems: Lists.page)
    listed = made
    return made
  }

  /// One level of the tree (`pages:children`): the pages under `parent`, the top level when nil,
  /// held from the first read of it.
  func level(_ parent: PageID?) -> Pages<PageRow> {
    if let held = levels[parent] { return held }
    let made = Pages<PageRow>(
      client, "pages:children", ["space": id, "parent": parent], numItems: Lists.page)
    levels[parent] = made
    return made
  }

  /// The tree as the sidebar shows it: the top level, and under each expanded page its level, each
  /// followed by the line that reads its next page while more remain. Only the table that shows
  /// them lays them (`lay()`), in the turn it applies what changed, so the rows it counts are always
  /// these lines; it reads them here, where they are kept once.
  @ObservationIgnored private(set) var lines: [TreeItem] = []
  /// The line of each top-level page, and where the top level's own lines end.
  @ObservationIgnored private var starts: [Int] = []
  @ObservationIgnored private var closed = 0
  /// What the lines beyond the top level were laid from: the pages expanded then, and whether a drop
  /// has since moved a line ahead of the answer that moves its page, which lays them all again.
  private enum Basis: Equatable {
    case laid(Set<PageID>)
    case dropped(Set<PageID>)
  }
  @ObservationIgnored private var basis = Basis.laid([])
  /// Each expanded level's answers the lines were laid from.
  @ObservationIgnored private var laidLevels: [PageID: Int] = [:]

  /// The answers the lines are laid from, the top level's and each expanded level's, and what is
  /// expanded: read where a view follows the tree without laying it.
  var answers: [Int] {
    [level(nil).answers] + expanded.map { level($0).answers }
  }

  /// Lays the lines again from the first top-level page whose read moved, so a landing page costs
  /// its own rows; a change under an expanded page, to what is expanded, or a drop lays them all.
  /// The lines laid are compared with those they replace, and the change returned is the span
  /// between the lines both share at their start and end, and the shared lines whose own line or
  /// disclosure moved.
  func lay() -> TreeChange {
    let top = level(nil)
    let results = top.results
    var from = min(top.take(), starts.count)
    let was: Set<PageID>
    switch basis {
    case .laid(let open), .dropped(let open): was = open
    }
    var moved = basis != .laid(expanded)
    for (parent, answers) in laidLevels where level(parent).answers != answers { moved = true }
    if moved {
      from = 0
      basis = .laid(expanded)
      laidLevels = [:]
    }
    let line = from < starts.count ? starts[from] : closed
    var next: [TreeItem] = []
    var begun: [Int] = []
    var previous = from > 0 ? results[from - 1].id : nil
    for page in results[from...] {
      begun.append(line + next.count)
      next.append(.page(TreeRow(row: page, above: [], previous: previous)))
      if expanded.contains(page.id) { lay(page.id, above: [page.id], into: &next) }
      previous = page.id
    }
    let shut = line + next.count
    switch top.status {
    case .canLoadMore, .loadingMore: next.append(.more(parent: nil, depth: 0))
    case .loadingFirstPage, .exhausted: break
    }
    var relaid: [Int] = []
    func stays(_ old: TreeItem, _ new: TreeItem, at index: Int) -> Bool {
      guard old.id == new.id else { return false }
      if old != new {
        relaid.append(index)
      } else if case .page(let row) = new, was.contains(row.id) != expanded.contains(row.id) {
        relaid.append(index)
      }
      return true
    }
    let old = lines.count - line
    var head = 0
    while head < old, head < next.count, stays(lines[line + head], next[head], at: line + head) { head += 1 }
    var tail = 0
    while tail < old - head, tail < next.count - head,
      stays(lines[lines.count - 1 - tail], next[next.count - 1 - tail], at: line + next.count - 1 - tail)
    {
      tail += 1
    }
    lines.replaceSubrange(line..., with: next)
    starts.replaceSubrange(from..., with: begun)
    closed = shut
    let removed = old - head - tail
    let inserted = next.count - head - tail
    guard removed > 0 || inserted > 0 || !relaid.isEmpty else { return .none }
    return .span(at: line + head, removed: removed, inserted: inserted, relaid: relaid)
  }

  /// Moves a line where a drop put it, as the table already shows it; the next lay lays them all
  /// against the moved lines.
  func move(line source: Int, to destination: Int) {
    lines.insert(lines.remove(at: source), at: destination)
    switch basis {
    case .laid(let open), .dropped(let open): basis = .dropped(open)
    }
  }

  private func lay(_ parent: PageID, above: [PageID], into items: inout [TreeItem]) {
    let level = level(parent)
    laidLevels[parent] = level.answers
    var previous: PageID?
    for page in level.results {
      items.append(.page(TreeRow(row: page, above: above, previous: previous)))
      if expanded.contains(page.id) { lay(page.id, above: above + [page.id], into: &items) }
      previous = page.id
    }
    switch level.status {
    case .canLoadMore, .loadingMore: items.append(.more(parent: parent, depth: above.count))
    case .loadingFirstPage, .exhausted: break
    }
  }

  /// The space's row as it stands now.
  var entry: SpaceEntry { row.value ?? first }

  var kind: SpaceKind { entry.space.kind }
  /// This account's membership of the space.
  var membership: MemberRow { entry.member }
  var role: Role { membership.role }
  /// The space's name as its row carries it.
  var name: String {
    let shown = entry.name?.shown ?? ""
    return shown.isEmpty ? "Untitled space" : shown
  }
  /// Whether this device's role writes here: an editor's or an owner's. A write that seals no value, adds
  /// no member and removes none (an icon, a tag, a page's lock, a move, the trash, a role, a link turned
  /// off) takes no key, so a locked device makes it too (docs/spec/fields/sealed.yaml, Rooted).
  var writable: Bool { role.rank >= Role.editor.rank }
  /// Whether this device writes what this space seals, adds or removes a member: its role writes and its
  /// keys are not locked, since a locked device trusts no audience (docs/spec/sync/keys.yaml, Approved,
  /// Trusted; docs/spec/fields/sealed.yaml, Rooted).
  var editable: Bool { writable && workspace?.lock != .locked }

  /// Why this account can't move `page` to Trash, nil when it can: a viewer changes nothing.
  func trashRefusal(_ page: PageID) -> String? {
    if !writable { return "You can read \(name) but not change it. Ask its owner to make you an editor." }
    return nil
  }

  /// The row of `page` among the pages the list or the tree loaded, nil where none did.
  func row(_ page: PageID) -> PageRow? {
    listed?.results.first { $0.id == page }
      ?? levels.values.lazy.compactMap { $0.results.first { $0.id == page } }.first
  }

  func reopen() {
    row.reopen()
    listed?.reopen()
    for level in levels.values { level.reopen() }
  }

  func close() {
    seating?.cancel()
    row.close()
    listed?.close()
    for level in levels.values { level.close() }
  }
}

/// One page of a space's tree as the sidebar shows it: its row, the pages above it, the topmost
/// first, and the sibling shown before it.
struct TreeRow: Equatable, Identifiable {
  let row: PageRow
  let above: [PageID]
  let previous: PageID?

  var id: PageID { row.id }
  var depth: Int { above.count }
  var parent: PageID? { above.last }
}

/// A line of a space's tree: a page, or the row that reads the next page of a level.
enum TreeItem: Equatable, Identifiable {
  case page(TreeRow)
  case more(parent: PageID?, depth: Int)

  var id: String {
    switch self {
    case .page(let row): row.id.rawValue
    case .more(let parent, _): "more:\(parent?.rawValue ?? "")"
    }
  }
}

/// How one lay changed a space's lines.
enum TreeChange: Equatable {
  case none
  /// The lines from `at` that numbered `removed` are now `inserted` lines, and the lines at
  /// `relaid`, numbered as they now stand, are the same lines laid anew.
  case span(at: Int, removed: Int, inserted: Int, relaid: [Int])
}

/// Where a drop over a row puts the dragged page.
enum Drop { case before, after }
