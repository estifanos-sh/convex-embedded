import ConvexMobile
import Foundation
import Observation

/// Where the detail shows, or the compact stack pushes.
enum Route: Hashable {
  case space(String)
  case page(String)
  case trash
  case settings
  case devices
}

/// The sheet over the workspace.
enum Sheet: Identifiable, Equatable {
  case newSpace
  case share(String)
  case search(String)
  case scan(Purpose)
  /// Another device's request, read: the approval, as the scanner shows it after a scan.
  case approve(String)

  var id: String {
    switch self {
    case .newSpace: "new"
    case .share(let space): "share \(space)"
    case .search: "search"
    case .scan(let scanning): "scan \(scanning)"
    case .approve: "approve"
    }
  }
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

/// A write the deployment refused, shown once as a banner: the device keeps it in the page's
/// history (docs/spec/mutations/revisions.yaml).
struct Refused: Equatable, Identifiable {
  let id = UUID()
  let page: String
  let title: String
  let reason: String
}

/// The signed-in user's workspace: their spaces, each space's page tree, this device's favorites
/// and recent pages, the device's keys, and each page opened, held for the session.
@MainActor @Observable
final class Workspace {
  /// The signed-in Convex Auth user, as a `members` row names them.
  let user: String
  let name: String
  let client: ConvexClient
  let spaces: Pages<SpaceEntry>
  let pins: Pages<PageRow>
  let recent: Pages<Visit>
  let keys: Live<KeysState>
  let devices: Live<[DeviceRow]>
  /// The page, trash or settings the wide layout's detail shows.
  var detail: Route?
  /// The compact layout's stack above the sidebar.
  var path: [Route] = []
  var sheet: Sheet?
  var failure: Failure?
  var refused: Refused?
  private(set) var models: [String: SpaceModel] = [:]
  @ObservationIgnored private(set) weak var app: AppModel?
  @ObservationIgnored private var opened: [String: PageModel] = [:]

  init(app: AppModel, user: String, name: String) {
    self.app = app
    self.user = user
    self.name = name
    client = app.client
    spaces = Pages(client, "spaces:list", numItems: 64)
    pins = Pages(client, "local/pins:pinned", numItems: 64)
    recent = Pages(client, "local/recent:list", numItems: 8)
    keys = Live(client, "_embedded/keys:state")
    devices = Live(client, "_embedded/keys:devices")
    spaces.changed = { [weak self] in self?.listed() }
  }

  /// The spaces in the order the list answered them.
  var ordered: [SpaceModel] { spaces.results.compactMap { models[$0.id] } }

  var pinned: Set<String> { Set(pins.results.map(\.id)) }


  /// The device's lock as the screens read it, nil while the keys load.
  var lock: KeysState.Kind? { keys.value?.kind }

  private func listed() {
    spaces.loadAll()
    for entry in spaces.results {
      if let held = models[entry.id] {
        held.listed(entry)
      } else {
        models[entry.id] = SpaceModel(entry, workspace: self)
      }
    }
  }

  func space(_ id: String) -> SpaceModel? { models[id] }

  /// The page `id` names, opened once and held for the rest of the session, so it opens again at
  /// once and offline.
  func page(_ id: String, in space: SpaceModel) -> PageModel {
    if let held = opened[id] { return held }
    let page = PageModel(id: id, space: space, workspace: self)
    opened[id] = page
    return page
  }

  /// The page already held, or one opened in the space its row names.
  func page(_ id: String) -> PageModel? {
    if let held = opened[id] { return held }
    for model in models.values where model.holds(id) { return page(id, in: model) }
    return nil
  }

  /// Shows `route` in the detail, or pushed on the compact stack over home.
  func show(_ route: Route) {
    detail = route
    path = [route]
    if case .page(let id) = route { visit(id) }
  }

  /// Opens `page`, over its space's screen when that is the one shown.
  func open(_ page: String) {
    if let space = models.values.first(where: { $0.holds(page) }), path.last == .space(space.id) {
      push(.page(page))
    } else {
      show(.page(page))
    }
  }

  /// Pushes a page over the one shown, on the compact stack, as a subpage link does.
  func push(_ route: Route) {
    detail = route
    path.append(route)
    if case .page(let id) = route { visit(id) }
  }

  private func visit(_ id: String) {
    let at = Date().timeIntervalSince1970 * 1000
    Task { await run("local/recent:visit", ["page": id, "at": at]) }
  }

  func toggleFavorite(_ page: String) async {
    do {
      let _: Bool = try await client.mutation("local/pins:toggle", with: ["page": page])
    } catch {
      failure = Failure(error)
    }
  }

  /// A new space named `title`, the caller its owner, holding no page: the id the space list holds
  /// it under, nil when refused. The create answers the id this device minted, which `spaces:get`
  /// resolves to the row's own id, so the space is shown once the list holds it under that id. A
  /// private space's name is sealed by a second call, since a call seals only to an audience that
  /// stands when it is made, and only once this device holds the rows `spaces:seal` reads, the
  /// space with its membership and its name row: a call with a sealed argument is never handed to
  /// the deployment to decide (docs/spec/fields/sealed.yaml, Unkeyed), so on rows not held it
  /// refuses and the name stays unsealed.
  func create(_ kind: SpaceKind, title: String) async -> String? {
    let made: String
    do {
      made = try await client.mutation(
        "spaces:create", with: ["kind": kind.rawValue, "name": kind == .shared ? title : ""])
    } catch {
      failure = Failure(error)
      return nil
    }
    let read = Live<SpaceRead>(client, "spaces:get", ["id": made])
    let named = kind == .private ? Live<NameRow?>(client, "spaces:name", ["id": made]) : nil
    defer {
      read.close()
      named?.close()
    }
    await until { [weak self] in
      guard let self else { return true }
      if self.spaces.failed != nil || read.failed != nil || named?.failed != nil { return true }
      guard let id = read.value?.space._id, self.models[id] != nil else { return false }
      return named.map { $0.value.flatMap({ $0 }) != nil } ?? true
    }
    if let failed = spaces.failed ?? read.failed ?? named?.failed {
      failure = failed
      return made
    }
    let space = read.value?.space._id ?? made
    guard kind == .private else { return space }
    do {
      try await client.mutation("spaces:seal", with: ["space": space, "sealed": title])
    } catch {
      failure = Failure(error)
    }
    return space
  }

  /// A new page in `space` under `parent`, opened.
  func create(in space: SpaceModel, under parent: String?) async {
    var args: [String: ConvexEncodable?] = [
      "space": space.id, "parent": parent, "after": nil, "title": "",
    ]
    if space.kind == .private { args["sealed"] = "" }
    do {
      let made: String = try await client.mutation("pages:create", with: args)
      if let parent { space.collapsed.remove(parent) }
      // The id answered is the one this device minted; by now its row may be listed under its
      // hosted id, which `page(_:)` would never find, so the page opens in the space it was made in
      // (docs/spec/storage/ids.md, Reached).
      _ = page(made, in: space)
      show(.page(made))
    } catch {
      failure = Failure(error)
    }
  }

  func trash(_ page: String) async {
    if detail == .page(page) { detail = nil }
    path.removeAll { $0 == .page(page) }
    await run("pages:trash", ["id": page])
  }

  /// Deletes `space` for everyone in it when this account owns it (`spaces:remove`), or leaves it
  /// (`members:remove` of its own membership), first closing whatever of it is shown.
  func end(_ space: SpaceModel) async {
    if sheet == .share(space.id) { sheet = nil }
    let shown: (Route) -> Bool = { route in
      switch route {
      case .space(let id): id == space.id
      case .page(let id): space.holds(id)
      default: false
      }
    }
    path.removeAll(where: shown)
    if let detail, shown(detail) { self.detail = nil }
    if space.role == .owner {
      await run("spaces:remove", ["id": space.id])
    } else {
      await run("members:remove", ["id": space.membership.id])
    }
  }

  func restore(_ page: String) async { await run("pages:restore", ["id": page]) }

  func purge(_ page: String) async { await run("pages:purge", ["id": page]) }

  /// Drag in the sidebar: `page` dropped `where` `target` in `space`'s tree.
  func move(_ page: String, onto target: String, _ place: Tree.Drop, in space: SpaceModel) async {
    guard let moved = space.tree.moved(page, target, place) else { return }
    await run("pages:move", ["id": page, "parent": moved.parent, "after": moved.after])
  }

  /// Takes a page to its space's top level, last.
  func lift(_ page: String, in space: SpaceModel) async {
    await run("pages:move", ["id": page, "parent": nil, "after": space.tree.last])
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
  func invite(_ space: String, as role: Role, site: String) async throws -> String {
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
  func join(_ token: String) async throws -> String {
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
    keys.reopen()
    devices.reopen()
    for model in models.values { model.reopen() }
    for page in opened.values { page.reopen() }
  }

  func close() async {
    spaces.close()
    pins.close()
    recent.close()
    keys.close()
    devices.close()
    for model in models.values { model.close() }
    for page in opened.values { await page.close() }
    opened = [:]
  }
}

/// One space: its row and page tree, its pages, and which of them the sidebar folds.
@MainActor @Observable
final class SpaceModel: Identifiable {
  let id: String
  private(set) var entry: SpaceEntry
  let row: Live<SpaceRead>
  let pages: Pages<PageRow>
  /// A private space's sealed name, which `spaces:list` leaves out; nil for a shared space.
  let sealedName: Live<NameRow?>?
  var collapsed: Set<String> = [] {
    didSet { if collapsed != oldValue { build() } }
  }
  private(set) var tree = Tree(nodes: [], pages: [:], collapsed: [])
  @ObservationIgnored private weak var workspace: Workspace?

  init(_ entry: SpaceEntry, workspace: Workspace) {
    id = entry.id
    self.entry = entry
    self.workspace = workspace
    row = Live(workspace.client, "spaces:get", ["id": entry.id])
    pages = Pages(workspace.client, "pages:list", ["space": entry.id], numItems: 64)
    sealedName = entry.space.kind == .private ? Live(workspace.client, "spaces:name", ["id": entry.id]) : nil
    row.changed = { [weak self] in self?.build() }
    pages.changed = { [weak self] in
      self?.pages.loadAll()
      self?.build()
    }
  }

  func listed(_ next: SpaceEntry) {
    if next != entry { entry = next }
  }

  var kind: SpaceKind { entry.space.kind }
  /// This account's membership of the space.
  var membership: MemberRow { row.value?.member ?? entry.member }
  var role: Role { membership.role }
  /// A shared space's name comes with `spaces:list`; a private one's sealed name, which that list
  /// leaves out, with `spaces:name`, waiting for this space alone.
  var name: String {
    let shown = (entry.name ?? sealedName?.value.flatMap { $0 })?.shown ?? ""
    return shown.isEmpty ? "Untitled space" : shown
  }
  var editable: Bool { role.rank >= Role.editor.rank }

  /// Why this account can't move `page` to Trash, nil when it can: a viewer changes nothing.
  func trashRefusal(_ page: String) -> String? {
    if !editable { return "You can read \(name) but not change it. Ask its owner to make you an editor." }
    return nil
  }

  /// Whether the page is this space's, as far as the loaded rows and the tree tell.
  func holds(_ page: String) -> Bool {
    byId[page] != nil || tree.rows.contains { $0.page == page }
  }

  @ObservationIgnored private var byId: [String: PageRow] = [:]

  func row(_ page: String) -> PageRow? { byId[page] }

  /// The pages above `page`, the top first.
  func ancestors(_ page: String) -> [String] { tree.ancestors(page) }

  private func build() {
    byId = Dictionary(pages.results.map { ($0.id, $0) }, uniquingKeysWith: { $1 })
    let next = Tree(nodes: (row.value?.space ?? entry.space).pages, pages: byId, collapsed: collapsed)
    if next != tree { tree = next }
  }

  func reopen() {
    row.reopen()
    pages.reopen()
    sealedName?.reopen()
  }

  func close() {
    row.close()
    pages.close()
    sealedName?.close()
  }
}

/// A space's page tree as the sidebar shows it, as `demos/notes/lib/workspace.ts` builds it: the
/// space row's tree in pre-order joined to the page rows loaded so far, a trashed page hiding with
/// its subpages. Built whole from one answer of each, in one pass over the nodes.
struct Tree: Equatable {
  /// One visible row: the page row once a page of `pages:list` delivered it, since the tree may
  /// name it first.
  struct Row: Equatable, Identifiable {
    let page: String
    let row: PageRow?
    let depth: Int
    let parent: String?
    let children: Bool

    var id: String { page }
  }

  /// Where a drop over a row puts the dragged page.
  enum Drop { case before, inside, after }

  let rows: [Row]
  private let nodes: [(page: String, parent: String?)]

  init(nodes tree: [TreeNode], pages: [String: PageRow], collapsed: Set<String>) {
    var byKey: [String: String] = [:]
    for node in tree { if let key = node._id { byKey[key] = node.page } }
    let nodes = tree.map { node in (page: node.page, parent: node.parent.flatMap { byKey[$0] }) }
    let parents = Set(nodes.compactMap(\.parent))
    var depth: [String: Int] = [:]
    var hidden: Set<String> = []
    var rows: [Row] = []
    for node in nodes {
      let row = pages[node.page]
      let level = node.parent.map { (depth[$0] ?? 0) + 1 } ?? 0
      depth[node.page] = level
      if node.parent.map(hidden.contains) == true || row?.trashedAt != nil {
        hidden.insert(node.page)
        continue
      }
      if collapsed.contains(node.page) { hidden.insert(node.page) }
      rows.append(Row(page: node.page, row: row, depth: level, parent: node.parent, children: parents.contains(node.page)))
    }
    self.nodes = nodes
    self.rows = rows
  }

  static func == (a: Tree, b: Tree) -> Bool { a.rows == b.rows }

  /// The last page at the top level.
  var last: String? { nodes.last { $0.parent == nil }?.page }

  /// The `pages:move` arguments that put `page` `place` relative to `target`: before or after it
  /// among its siblings, or last inside it; nil when the drop would put a page inside itself.
  func moved(_ page: String, _ target: String, _ place: Drop) -> (parent: String?, after: String?)? {
    if page == target || ancestors(target).contains(page) { return nil }
    guard let at = nodes.first(where: { $0.page == target }) else { return nil }
    let parent = place == .inside ? target : at.parent
    let siblings = nodes.filter { $0.parent == parent && $0.page != page }.map(\.page)
    switch place {
    case .inside: return (parent, siblings.last)
    case .after: return (parent, target)
    case .before:
      let index = siblings.firstIndex(of: target) ?? 0
      return (parent, index > 0 ? siblings[index - 1] : nil)
    }
  }

  /// The pages above `page`, the top first.
  func ancestors(_ page: String) -> [String] {
    let parents = Dictionary(nodes.map { ($0.page, $0.parent) }, uniquingKeysWith: { $1 })
    var found: [String] = []
    var at = parents[page] ?? nil
    while let next = at, !found.contains(next) {
      found.insert(next, at: 0)
      at = parents[next] ?? nil
    }
    return found
  }
}
