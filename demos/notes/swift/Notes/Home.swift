import ConvexEmbedded
import SwiftUI

/// Home: what needs the person first, in plain words, then the spaces, favorites and recent pages.
/// Compose names a destination when more than one space can take a page.
struct HomeScreen: View {
  let app: AppModel
  let workspace: Workspace
  @State private var search: Search?
  @State private var ending: SpaceModel?
  @Environment(\.horizontalSizeClass) private var size

  private var destinations: [SpaceModel] {
    if case .space = workspace.detail { return [] }
    return workspace.ordered.filter { $0.editable && ($0.kind == .shared || workspace.lock == .unlocked) }
  }

  var body: some View {
    Group {
      if let search, !search.query.trimmingCharacters(in: .whitespaces).isEmpty {
        SearchResults(workspace: workspace, search: search)
      } else {
        list
      }
    }
    .navigationBarTitleDisplayMode(.inline)
    .searchable(text: Binding(get: { search?.query ?? "" }, set: { search?.query = $0 }), prompt: "Search")
    .toolbar {
      ToolbarItem(placement: .topBarLeading) { SyncButton(app: app, workspace: workspace) }
      ToolbarItem(placement: .topBarTrailing) { NewMenu(workspace: workspace) }
      ToolbarSpacer(.fixed, placement: .topBarTrailing)
      ToolbarItem(placement: .topBarTrailing) {
        Button {
          workspace.show(.settings)
        } label: {
          PersonMark(user: workspace.user, name: workspace.name, size: 32)
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Settings, signed in as \(workspace.name)")
      }
      .sharedBackgroundVisibility(.hidden)
      DefaultToolbarItem(kind: .search, placement: .bottomBar)
      let writable = destinations
      if let first = writable.first {
        ToolbarSpacer(size == .regular ? .flexible : .fixed, placement: .bottomBar)
        ToolbarItem(placement: .bottomBar) {
          if writable.count == 1 {
            WriteButton(workspace: workspace, space: first)
          } else {
            Menu("New page", systemImage: Icon.compose.symbol) {
              ForEach(writable) { space in
                Button(space.name) { Task { await workspace.create(in: space, under: nil) } }
              }
            }
          }
        }
      }
    }
    .onAppear {
      if search == nil { search = Search(workspace: workspace) }
    }
    .endingSpace(workspace, asking: $ending)
  }

  private var list: some View {
    List {
      notices
      unsaved
      Section { spaces }
      Favorites(workspace: workspace)
      Recent(workspace: workspace)
    }
    .grouped()
  }

  @ViewBuilder private var notices: some View {
    if let failure = workspace.failure {
      Section {
        FailureRow(failure: failure) { workspace.failure = nil }
      }
    }
  }

  /// What of this person's the deployment refused, one card a page or call, naming the page and
  /// saying why and what to do; a card opens its page and a swipe dismisses it. Nothing shows until
  /// the list's first page lands, and it grows a page at a time.
  @ViewBuilder private var unsaved: some View {
    if !workspace.unsaved.results.isEmpty {
      Section("Not saved") {
        ForEach(workspace.unsaved.results) { refused in
          UnsavedLine(workspace: workspace, refused: refused)
        }
        Further(workspace.unsaved)
      }
    }
  }

  @ViewBuilder private var firstSpaceActions: some View {
    Button("New space") { workspace.sheet = .newSpace }
      .buttonStyle(Ink(compact: true))
      .fixedSize()
    Button("Scan to join") { workspace.sheet = .scan(.join) }
      .buttonStyle(Quiet())
      .fixedSize()
  }

  @ViewBuilder private var spaces: some View {
    if workspace.spaces.status == .loadingFirstPage {
      if let failed = workspace.spaces.failed {
        if let kind = SealedState.of(failed, lock: workspace.lock) {
          SealedState(kind: kind)
        } else {
          FailureRow(failure: failed) { workspace.spaces.reopen() }
        }
      } else if case .outdated = app.connection.stance {
        // A deployment of another wire contract answers no first page until the two match
        // (docs/spec/sync/replication.yaml, Mismatch), so the wait shows why, with its code.
        VStack(alignment: .leading, spacing: Theme.spaceSm) {
          Text("Needs an update").font(.title3.weight(.semibold)).foregroundStyle(Theme.contentPrimary)
          Text("This app and its server are on different versions, so nothing can load yet. It carries on by itself once they match.")
            .font(.subheadline).foregroundStyle(Theme.contentSecondary)
          Details(code: "EMBEDDED_PROTOCOL_MISMATCH")
        }
        .frame(maxWidth: .infinity, alignment: .leading)
      } else {
        ProgressView().frame(maxWidth: .infinity)
      }
    } else if workspace.ordered.isEmpty, workspace.spaces.status == .exhausted {
      VStack(alignment: .leading, spacing: Theme.spaceSm) {
        Text("Make your first space").font(.title3.weight(.semibold)).foregroundStyle(Theme.contentPrimary)
        Text("A space holds your pages. Seal it to your own devices, or share it with people you invite.")
          .font(.subheadline).foregroundStyle(Theme.contentSecondary)
        ViewThatFits(in: .horizontal) {
          HStack(spacing: Theme.spaceSm) { firstSpaceActions }
          VStack(alignment: .leading, spacing: Theme.spaceSm) { firstSpaceActions }
        }
        .padding(.top, Theme.spaceXs)
      }
      .padding(.vertical, Theme.spaceXs)
    } else {
      ForEach(workspace.ordered) { space in
        SpaceLine(workspace: workspace, space: space, ending: $ending)
      }
      Further(workspace.spaces)
    }
  }
}

/// A space in Home's list: whether it is sealed or shared, its name, and under it what kind it is,
/// whether this account only reads it, and its pages in words once every page has arrived, never a
/// count that grows.
private struct SpaceLine: View {
  let workspace: Workspace
  let space: SpaceModel
  @Binding var ending: SpaceModel?
  @ScaledMetric(relativeTo: .body) private var tile: CGFloat = 36
  @Environment(\.dynamicTypeSize) private var type
  #if DRILL
  @Environment(\.rendered) private var rendered
  #endif

  var body: some View {
    #if DRILL
    let _ = rendered?.count("space")
    #endif
    let large = type.isAccessibilitySize
    Button {
      workspace.show(locked && workspace.lock == .locked ? .devices : .space(space.id))
    } label: {
      HStack(spacing: Theme.spaceMd) {
        let layout = large ? AnyLayout(VStackLayout(alignment: .leading, spacing: Theme.spaceXs)) : AnyLayout(HStackLayout(spacing: Theme.spaceMd))
        layout {
          Image(systemName: (space.kind == .private ? Icon.sealed : Icon.shared).symbol)
            .font(.body.weight(.medium))
            .foregroundStyle(Theme.contentPrimary)
            .frame(width: tile, height: tile)
            .background(Theme.backgroundInset, in: RoundedRectangle(cornerRadius: tile / 4, style: .continuous))
            .accessibilityHidden(true)
          VStack(alignment: .leading, spacing: 2) {
            Text(space.name).foregroundStyle(Theme.contentPrimary).lineLimit(large ? nil : 1)
            Text(detail).font(.subheadline).foregroundStyle(Theme.contentSecondary).lineLimit(large ? nil : 1)
          }
        }
        Spacer(minLength: Theme.spaceSm)
        Chevron()
      }
      .contentShape(.rect)
    }
    .buttonStyle(.plain)
    .contextMenu {
      Button("Share", systemImage: Icon.shared.symbol) { workspace.sheet = .share(space.id) }
      Divider()
      Button(space.ending, systemImage: space.endingIcon.symbol, role: .destructive) { ending = space }
    }
  }

  /// A sealed space whose name reads as its envelope, which this device holds no key to open.
  private var locked: Bool { space.entry.name?.name.opened == nil && space.entry.name != nil }

  private var detail: String {
    if locked { return "Sealed · Locked" }
    var parts = [space.kind == .private ? "Sealed" : "Shared"]
    if !space.editable { parts.append("View only") }
    return parts.joined(separator: " · ")
  }
}

extension PageRow {
  /// The name with its emoji, as a list shows it.
  var label: String { icon.map { $0.isEmpty ? shown : "\($0) \(shown)" } ?? shown }
}

/// A favorite or recent page: its name, and when it was last edited; where, once there is more than
/// one space it could be in.
/// The favorites, a section of their own: a title keystroke answers them anew, which re-runs this
/// section and not the rest of Home.
private struct Favorites: View {
  let workspace: Workspace

  var body: some View {
    let pins = workspace.pins.results
    if !pins.isEmpty {
      Section {
        ForEach(pins) { page in
          PageLine(workspace: workspace, page: page)
        }
      } header: {
        Header("Favorites")
      }
    }
  }
}

/// The pages this device opened last, a section of their own, as `Favorites`.
private struct Recent: View {
  let workspace: Workspace

  var body: some View {
    let recent = workspace.recent.results
    if !recent.isEmpty {
      Section {
        ForEach(recent) { visit in
          PageLine(workspace: workspace, page: visit.page)
        }
      } header: {
        Header("Recent")
      }
    }
  }
}

/// One card of "Not saved": its page named and opened once `rev:page` answers it readable, why it
/// was refused and what to do; a swipe dismisses it.
private struct UnsavedLine: View {
  let workspace: Workspace
  let refused: Unsaved
  @State private var page: Live<PageRow?>?

  var body: some View {
    let named = page?.value ?? nil
    Button {
      if let named { workspace.show(.page(named.id, named.space)) }
    } label: {
      Notice(
        title: refused.title, context: refused.context(page?.state), detail: refused.why, unread: true,
        code: refused.unexplained)
        .frame(maxWidth: .infinity, alignment: .leading)
        .contentShape(.rect)
    }
    .buttonStyle(.plain)
    .swipeActions(edge: .trailing) {
      Button("Dismiss") { Task { await workspace.dismiss(refused) } }
    }
    .task(id: refused.place) {
      if let place = refused.page { page = Live(workspace.client, "rev:page", ["place": place]) }
    }
    .onDisappear { page?.close() }
  }
}

private struct PageLine: View {
  let workspace: Workspace
  let page: PageRow

  var body: some View {
    Button {
      workspace.show(.page(page.id, page.space))
    } label: {
      PageLabel(icon: page.icon, name: page.shown, detail: Text(detail))
        .frame(maxWidth: .infinity, alignment: .leading)
      .contentShape(.rect)
    }
    .buttonStyle(.plain)
    .trashable(workspace: workspace, space: workspace.space(page.space), page: page.id)
  }

  private var detail: String {
    let edited = "Edited \(relative(page.updatedAt))"
    guard workspace.ordered.count > 1, let space = workspace.space(page.space) else { return edited }
    return "\(space.name) · \(edited.lowercased())"
  }
}

/// A page as a list shows it: its emoji, or a page symbol, in the leading column, and its name with
/// a line under it beside that column.
struct PageLabel: View {
  let icon: String?
  let name: String
  let detail: Text
  var lines = 1

  var body: some View {
    Label {
      VStack(alignment: .leading, spacing: 2) {
        Text(name).foregroundStyle(Theme.contentPrimary).lineLimit(1)
        detail.font(.subheadline).foregroundStyle(Theme.contentSecondary).lineLimit(lines)
      }
    } icon: {
      if let icon, !icon.isEmpty { Text(icon) } else { Image(systemName: Icon.page.symbol).foregroundStyle(Theme.contentSecondary) }
    }
  }
}

/// Delete space for its owner, Leave space for anyone else, each asked first by a dialog naming the
/// space; set `asking` to the space to ask. A locked device says why it can't instead, since its
/// delete and leave are refused (docs/spec/sync/keys.yaml, Approved, Trusted).
struct EndingSpace: ViewModifier {
  let workspace: Workspace
  @Binding var asking: SpaceModel?

  func body(content: Content) -> some View {
    let owner = asking?.role == .owner
    let locked = workspace.lock == .locked
    content.confirmationDialog(
      owner ? "Delete \(asking?.name ?? "")?" : "Leave \(asking?.name ?? "")?",
      isPresented: Binding(get: { asking != nil && !locked }, set: { if !$0 { asking = nil } }),
      titleVisibility: .visible, presenting: asking
    ) { space in
      Button(owner ? "Delete space" : "Leave space", role: .destructive) { Task { await workspace.end(space) } }
    } message: { _ in
      Text(
        owner
          ? "Its pages, comments and files are deleted for everyone in it, right away. This can't be undone."
          : "Its pages leave your devices, and you stop getting its changes. An owner can invite you back.")
    }
    .alert(
      owner ? "This space can't be deleted here" : "This space can't be left here",
      isPresented: Binding(get: { asking != nil && locked }, set: { if !$0 { asking = nil } })
    ) {
      Button("OK", role: .cancel) {}
    } message: {
      Text("Add this device from one of your devices to change \(asking?.name ?? "this space") here.")
    }
  }
}

extension View {
  func endingSpace(_ workspace: Workspace, asking: Binding<SpaceModel?>) -> some View {
    modifier(EndingSpace(workspace: workspace, asking: asking))
  }
}

extension SpaceModel {
  /// What ending it is called for this account: Delete space for an owner, Leave space for anyone else.
  var ending: String { role == .owner ? "Delete space" : "Leave space" }
  /// Its glyph: a bin for deleting, the door out for leaving.
  var endingIcon: Icon { role == .owner ? .trash : .signOut }
}

/// The space list's +: a new space, or joining one by its code. A page is made inside its space.
struct NewMenu: View {
  let workspace: Workspace

  var body: some View {
    Menu("New", systemImage: Icon.new.symbol) {
      Button("New space", systemImage: Icon.space.symbol) { workspace.sheet = .newSpace }
      Button("Scan to join", systemImage: Icon.scanCode.symbol) { workspace.sheet = .scan(.join) }
    }
  }
}

/// Write: a new Untitled page in the space, opened.
struct WriteButton: View {
  let workspace: Workspace
  let space: SpaceModel

  var body: some View {
    Button("New page", systemImage: Icon.compose.symbol) {
      Task { await workspace.create(in: space, under: nil) }
    }
    .disabled(!space.editable)
    .keyboardShortcut("n")
  }
}

/// One space: its page tree, each row indented under its parent, or a word that it holds none yet.
/// A tap opens a page; dropping one page on another moves it inside.
struct SpaceScreen: View {
  let workspace: Workspace
  let space: SpaceModel
  @State private var ending: SpaceModel?
  @State private var refused: String?
  #if DRILL
  @Environment(\.rendered) private var rendered
  #endif

  var body: some View {
    content
      .background(Theme.backgroundPrimary)
      .navigationTitle(space.name)
      .navigationBarTitleDisplayMode(.inline)
      .toolbar {
        ToolbarItem(placement: .topBarTrailing) {
          Button("Share", systemImage: "person.2") { workspace.sheet = .share(space.id) }
        }
        ToolbarItem(placement: .topBarTrailing) {
          Menu("More", systemImage: Icon.more.symbol) {
            Button(space.ending, systemImage: space.endingIcon.symbol, role: .destructive) { ending = space }
          }
        }
        ToolbarSpacer(.flexible, placement: .bottomBar)
        ToolbarItem(placement: .bottomBar) { WriteButton(workspace: workspace, space: space) }
      }
      .endingSpace(workspace, asking: $ending)
      .alert("This page can't go to Trash", isPresented: Binding(get: { refused != nil }, set: { if !$0 { refused = nil } })) {
        Button("OK", role: .cancel) {}
      } message: {
        Text(refused ?? "")
      }
  }

  /// The tree once its first page answered; its states before that are a short list of their own.
  @ViewBuilder private var content: some View {
    let top = space.level(nil)
    if let failed = top.failed {
      List {
        Section {
          if let kind = SealedState.of(failed, lock: workspace.lock) {
            SealedState(kind: kind)
          } else {
            FailureRow(failure: failed) { space.reopen() }
          }
        }
      }
      .grouped()
    } else if top.status == .loadingFirstPage {
      ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
    } else {
      PageTree(
        workspace: workspace, space: space, answers: space.answers, expanded: space.expanded,
        pinned: workspace.pinned, failure: workspace.failure, refused: $refused,
        footer: space.kind == .private ? "Sealed. These pages open only on members' own devices." : nil
      )
      #if DRILL
      .environment(\.rendered, rendered)
      #endif
      .ignoresSafeArea()
      .overlay {
        if top.status == .exhausted, top.results.isEmpty {
          ContentUnavailableView {
            Label("No pages yet", systemImage: Icon.page.symbol)
          } description: {
            Text(space.editable ? "New page starts one, and everyone in the space sees it." : "Pages appear here once a member writes one.")
          }
        }
      }
    }
  }
}

/// A space's page tree as UIKit lays a long list: a table of fixed-height rows keyed by each line's
/// stable id, so a page landing inserts its rows and the table's cost is the rows that changed, with
/// the table's own separators, swipe actions, menus and drag reorder.
private struct PageTree: UIViewRepresentable {
  let workspace: Workspace
  let space: SpaceModel
  /// The answers the space's lines are laid from: a new one lays them again (`Lines.show`).
  let answers: [Int]
  let expanded: Set<PageID>
  let pinned: Set<PageID>
  let failure: Failure?
  @Binding var refused: String?
  let footer: String?
  #if DRILL
  @Environment(\.rendered) private var rendered
  #endif

  func makeCoordinator() -> Lines { Lines() }

  func makeUIView(context: Context) -> UITableView {
    context.coordinator.open(self)
  }

  func updateUIView(_ view: UITableView, context: Context) {
    context.coordinator.show(self)
  }

  /// What the line that closes the list shows, which alone lays it again.
  enum End: Equatable {
    case ahead
    case failed
    case read
  }

  /// The table's sections: the tree's lines, then a failure to dismiss when there is one.
  private static let pages = 0
  private static let failed = 1

  @MainActor
  final class Lines: NSObject, UITableViewDataSource, UITableViewDelegate, UITableViewDragDelegate, UITableViewDropDelegate {
    private var tree: PageTree?
    private weak var view: UITableView?
    /// What the table shows, set in the one main-thread step that lays the space's lines and
    /// applies what changed, so the rows it counts are always the lines it reads: the space, its
    /// lines' count and the footer.
    private enum Shown {
      case none
      case space(SpaceID, count: Int, footer: String?)
    }
    private var shown = Shown.none
    private var count: Int {
      if case .space(_, let count, _) = shown { count } else { 0 }
    }
    private var end: End?
    private var failure: Failure?

    func open(_ tree: PageTree) -> UITableView {
      self.tree = tree
      let view = UITableView(frame: .zero, style: .insetGrouped)
      self.view = view
      view.backgroundColor = .clear
      view.dataSource = self
      view.delegate = self
      view.dragDelegate = self
      view.dropDelegate = self
      view.dragInteractionEnabled = true
      view.estimatedRowHeight = 0
      view.estimatedSectionHeaderHeight = 0
      view.estimatedSectionFooterHeight = 0
      view.sectionHeaderTopPadding = 0
      view.register(UITableViewCell.self, forCellReuseIdentifier: Self.reuse)
      measure(view)
      view.registerForTraitChanges([UITraitPreferredContentSizeCategory.self]) { [weak self] (view: UITableView, _) in
        self?.measure(view)
        view.reloadData()
      }
      _ = tree.space.lay()
      shown = .space(tree.space.id, count: tree.space.lines.count, footer: tree.footer)
      failure = tree.failure
      end = Self.end(tree)
      return view
    }

    /// One height for every line, a page's line as a cell lays it at the reader's text size, so the
    /// table never measures or estimates a row it does not show.
    private func measure(_ view: UITableView) {
      let cell = UITableViewCell()
      cell.traitOverrides.preferredContentSizeCategory = view.traitCollection.preferredContentSizeCategory
      cell.contentConfiguration = UIHostingConfiguration { TreePage(title: "Ag", depth: 0, open: false) {} }
      let width = view.bounds.width > 0 ? view.bounds.width : view.window?.bounds.width ?? 390
      let fitted = cell.systemLayoutSizeFitting(
        CGSize(width: width, height: UIView.layoutFittingCompressedSize.height),
        withHorizontalFittingPriority: .required, verticalFittingPriority: .fittingSizeLevel)
      view.rowHeight = max(44, fitted.height.rounded(.up))
    }

    private static let reuse = "line"

    private static func end(_ tree: PageTree) -> End {
      let top = tree.space.level(nil)
      return top.failed != nil ? .failed : top.more ? .ahead : .read
    }

    /// Lays the space's lines and changes the table by what the lay changed: the span between the
    /// lines both share at their start and end is replaced, and a staying line is laid again only
    /// when its own line, its disclosure or the list's end changed. A landing page appends its
    /// lines, so what it costs is its own rows. Another space, or another footer, is a reload.
    func show(_ tree: PageTree) {
      self.tree = tree
      guard let view else { return }
      let change = tree.space.lay()
      let lines = tree.space.lines
      let end = Self.end(tree)
      let ended = end != self.end
      let failures = (failure != nil, tree.failure != nil)
      let refail = failure != nil && tree.failure != nil && failure != tree.failure
      let same = if case .space(tree.space.id, _, tree.footer) = shown { true } else { false }
      shown = .space(tree.space.id, count: lines.count, footer: tree.footer)
      failure = tree.failure
      self.end = end
      guard same else {
        view.reloadData()
        return readOn(view)
      }
      var removed: [IndexPath] = []
      var inserted: [IndexPath] = []
      var laid: [IndexPath] = []
      var fresh = 0..<0
      switch change {
      case .none: break
      case .span(let at, let gone, let added, let relaid):
        removed = (at..<(at + gone)).map { IndexPath(row: $0, section: PageTree.pages) }
        inserted = (at..<(at + added)).map { IndexPath(row: $0, section: PageTree.pages) }
        laid = relaid.map { IndexPath(row: $0, section: PageTree.pages) }
        fresh = at..<(at + added)
      }
      if ended, case .more(nil, 0)? = lines.last, !fresh.contains(lines.count - 1) {
        laid.append(IndexPath(row: lines.count - 1, section: PageTree.pages))
      }
      if !removed.isEmpty || !inserted.isEmpty || failures.0 != failures.1 {
        UIView.performWithoutAnimation {
          view.performBatchUpdates {
            view.deleteRows(at: removed, with: .none)
            view.insertRows(at: inserted, with: .none)
            if failures.0, !failures.1 { view.deleteSections([PageTree.failed], with: .none) }
            if !failures.0, failures.1 { view.insertSections([PageTree.failed], with: .none) }
          }
        }
      }
      if refail { laid.append(IndexPath(row: 0, section: PageTree.failed)) }
      if !laid.isEmpty { view.reconfigureRows(at: laid) }
      readOn(view)
    }

    /// The line that closes the list reads on as it shows, and one still showing once a page
    /// landed reads the next.
    private func readOn(_ view: UITableView) {
      guard let tree, case .more(nil, 0)? = tree.space.lines.last else { return }
      let path = IndexPath(row: tree.space.lines.count - 1, section: PageTree.pages)
      let top = tree.space.level(nil)
      if top.status == .canLoadMore, view.indexPathsForVisibleRows?.contains(path) == true { top.loadMore() }
    }

    func numberOfSections(in view: UITableView) -> Int {
      failure == nil ? 1 : 2
    }

    func tableView(_ view: UITableView, numberOfRowsInSection section: Int) -> Int {
      section == PageTree.pages ? count : 1
    }

    func tableView(_ view: UITableView, titleForFooterInSection section: Int) -> String? {
      section == PageTree.pages ? tree?.footer : nil
    }

    func tableView(_ view: UITableView, cellForRowAt path: IndexPath) -> UITableViewCell {
      let cell = view.dequeueReusableCell(withIdentifier: Self.reuse, for: path)
      guard let tree else { return cell }
      if path.section == PageTree.failed {
        let workspace = tree.workspace
        cell.contentConfiguration = UIHostingConfiguration {
          if let failure = tree.failure { FailureRow(failure: failure) { workspace.failure = nil } }
        }
        return cell
      }
      let item = tree.space.lines[path.row]
      let open = if case .page(let row) = item { tree.expanded.contains(row.id) } else { false }
      #if DRILL
      let rendered = tree.rendered
      #endif
      cell.contentConfiguration = UIHostingConfiguration {
        TreeLine(space: tree.space, item: item, open: open)
        #if DRILL
          .environment(\.rendered, rendered)
        #endif
      }
      return cell
    }

    func tableView(_ view: UITableView, willDisplay cell: UITableViewCell, forRowAt path: IndexPath) {
      if path.section == PageTree.pages, path.row == count - 1 { readOn(view) }
    }

    private func line(at path: IndexPath) -> TreeItem? {
      guard let lines = tree?.space.lines, path.section == PageTree.pages, path.row < lines.count else { return nil }
      return lines[path.row]
    }

    private func page(at path: IndexPath) -> TreeRow? {
      if case .page(let row)? = line(at: path) { row } else { nil }
    }

    func tableView(_ view: UITableView, shouldHighlightRowAt path: IndexPath) -> Bool {
      guard let tree, let item = line(at: path) else { return false }
      if case .more(let parent, let depth) = item {
        return depth > 0 && tree.space.level(parent).status == .canLoadMore
      }
      return true
    }

    func tableView(_ view: UITableView, didSelectRowAt path: IndexPath) {
      view.deselectRow(at: path, animated: true)
      guard let tree, let item = line(at: path) else { return }
      switch item {
      case .page(let row): tree.workspace.push(.page(row.id, tree.space.id))
      case .more(let parent, let depth): if depth > 0 { tree.space.level(parent).loadMore() }
      }
    }

    func tableView(_ view: UITableView, trailingSwipeActionsConfigurationForRowAt path: IndexPath) -> UISwipeActionsConfiguration? {
      guard let tree, let row = page(at: path) else { return nil }
      let page = row.id
      let trash = UIContextualAction(style: .normal, title: "Move to Trash") { [weak self] _, _, done in
        self?.trash(page)
        done(true)
      }
      trash.image = UIImage(systemName: Icon.trash.symbol)
      trash.backgroundColor = .systemRed
      let favorite = tree.pinned.contains(page)
      let pin = UIContextualAction(style: .normal, title: favorite ? "Remove from Favorites" : "Add to Favorites") { _, _, done in
        Task { await tree.workspace.toggleFavorite(page) }
        done(true)
      }
      pin.image = UIImage(systemName: favorite ? Icon.favorited.symbol : Icon.favorite.symbol)
      pin.backgroundColor = .systemOrange
      return UISwipeActionsConfiguration(actions: [trash, pin])
    }

    func tableView(_ view: UITableView, contextMenuConfigurationForRowAt path: IndexPath, point: CGPoint) -> UIContextMenuConfiguration? {
      guard let tree, let row = page(at: path) else { return nil }
      let page = row.id
      return UIContextMenuConfiguration(actionProvider: { [weak self] _ in
        var actions: [UIMenuElement] = []
        if tree.space.editable {
          actions.append(UIAction(title: "New page inside", image: UIImage(systemName: Icon.new.symbol)) { _ in
            Task { await tree.workspace.create(in: tree.space, under: page) }
          })
        }
        let favorite = tree.pinned.contains(page)
        actions.append(UIAction(
          title: favorite ? "Remove from Favorites" : "Add to Favorites",
          image: UIImage(systemName: favorite ? Icon.favorited.symbol : Icon.favorite.symbol)
        ) { _ in Task { await tree.workspace.toggleFavorite(page) } })
        if tree.space.writable, row.depth > 0 {
          actions.append(UIAction(title: "Move to top level", image: UIImage(systemName: "arrow.up.left")) { _ in
            Task { await tree.workspace.lift(page) }
          })
        }
        let trash = UIAction(title: "Move to Trash", image: UIImage(systemName: Icon.trash.symbol), attributes: .destructive) { _ in
          self?.trash(page)
        }
        return UIMenu(children: [UIMenu(options: .displayInline, children: actions), trash])
      })
    }

    private func trash(_ page: PageID) {
      guard let tree else { return }
      if let why = tree.space.trashRefusal(page) {
        tree.refused = why
      } else {
        Task { await tree.workspace.trash(page) }
      }
    }

    func tableView(_ view: UITableView, canMoveRowAt path: IndexPath) -> Bool {
      guard let tree, page(at: path) != nil else { return false }
      return tree.space.writable
    }

    func tableView(
      _ view: UITableView, targetIndexPathForMoveFromRowAt source: IndexPath, toProposedIndexPath proposed: IndexPath
    ) -> IndexPath {
      guard let lines = tree?.space.lines else { return proposed }
      let pages = lines.count - (lines.last.map { if case .more(nil, 0) = $0 { 1 } else { 0 } } ?? 0)
      guard proposed.section == PageTree.pages else { return IndexPath(row: max(0, pages - 1), section: PageTree.pages) }
      return IndexPath(row: min(proposed.row, max(0, pages - 1)), section: PageTree.pages)
    }

    /// A drop puts the page before the page it landed above, or after the last page when it landed
    /// at the end, as the list's own move did; the tree's next answer lays the lines again.
    func tableView(_ view: UITableView, moveRowAt source: IndexPath, to destination: IndexPath) {
      guard let tree, case .page(let moved) = tree.space.lines[source.row] else { return }
      tree.space.move(line: source.row, to: destination.row)
      let lines = tree.space.lines
      let rows = lines.compactMap { item -> TreeRow? in
        if case .page(let row) = item, row.id != moved.id { row } else { nil }
      }
      guard let last = rows.last else { return }
      let next = lines[(destination.row + 1)...].lazy.compactMap { item -> TreeRow? in
        if case .page(let row) = item { row } else { nil }
      }.first
      let (target, place): (TreeRow, Drop) = if let next { (next, .before) } else { (last, .after) }
      Task { await tree.workspace.move(moved.id, onto: target, place) }
    }

    func tableView(_ view: UITableView, itemsForBeginning session: UIDragSession, at path: IndexPath) -> [UIDragItem] {
      guard self.tableView(view, canMoveRowAt: path) else { return [] }
      let dragged = UIDragItem(itemProvider: NSItemProvider())
      dragged.localObject = path
      return [dragged]
    }

    func tableView(
      _ view: UITableView, dropSessionDidUpdate session: UIDropSession, withDestinationIndexPath path: IndexPath?
    ) -> UITableViewDropProposal {
      guard session.localDragSession != nil, view.hasActiveDrag else { return UITableViewDropProposal(operation: .forbidden) }
      return UITableViewDropProposal(operation: .move, intent: .insertAtDestinationIndexPath)
    }

    func tableView(_ view: UITableView, performDropWith coordinator: UITableViewDropCoordinator) {}
  }
}

/// One line of a space's page tree: a page indented a step a level with its disclosure, or the line
/// that reads a level's next page.
private struct TreeLine: View {
  let space: SpaceModel
  let item: TreeItem
  let open: Bool
  #if DRILL
  @Environment(\.rendered) private var rendered
  #endif

  var body: some View {
    #if DRILL
    let _ = rendered?.count("tree")
    #endif
    switch item {
    case .page(let row):
      let page = row.id
      TreePage(title: row.row.label, depth: row.depth, open: open) {
        withAnimation(.snappy) {
          if open { space.expanded.remove(page) } else { space.expanded.insert(page) }
        }
      }
    case .more(let parent, let depth):
      // The top level closes the list, so it reads on as its end appears.
      if depth == 0 {
        Further(space.level(parent))
      } else {
        Text("More pages")
          .foregroundStyle(space.level(parent).status == .canLoadMore ? Theme.contentSecondary : Theme.contentTertiary)
          .padding(.leading, CGFloat(depth) * Theme.layoutIndent + 28)
          .frame(maxWidth: .infinity, alignment: .leading)
          .contentShape(.rect)
      }
    }
  }
}

/// A page's line in the tree: its disclosure, its title on one line, indented a step a level.
private struct TreePage: View {
  let title: String
  let depth: Int
  let open: Bool
  let toggle: () -> Void

  var body: some View {
    HStack(spacing: Theme.spaceSm) {
      Button(action: toggle) {
        Image(systemName: "chevron.right")
          .font(.footnote.weight(.semibold))
          .foregroundStyle(Theme.contentSecondary)
          .rotationEffect(.degrees(open ? 90 : 0))
          .frame(width: 20, height: 28)
          .contentShape(.rect)
      }
      .buttonStyle(.plain)
      .accessibilityLabel(open ? "Collapse" : "Expand")
      Text(title).foregroundStyle(Theme.contentPrimary).lineLimit(1)
      Spacer(minLength: 0)
      Chevron()
    }
    .padding(.leading, CGFloat(depth) * Theme.layoutIndent)
    .contentShape(.rect)
  }
}

/// Move to Trash on a page row, as a trailing swipe and in its menu, shown to everyone: where this
/// account can't trash the page it says why instead of hiding the option.
private struct Trashable<Menu: View>: ViewModifier {
  let workspace: Workspace
  let space: SpaceModel?
  /// The row's page; a row that is no page has neither the swipe nor the menu.
  let page: PageID?
  let menu: Menu
  @State private var refused: String?

  func body(content: Content) -> some View {
    content
      .swipeActions(edge: .trailing) {
        // No destructive role: SwiftUI removes a destructive swipe's row before its action runs, which
        // hides the refusal and, when nothing is deleted, the wrong row.
        if page != nil {
          Button("Move to Trash", systemImage: Icon.trash.symbol, action: trash).labelStyle(.iconOnly).tint(.red)
        }
      }
      .contextMenu {
        if page != nil {
          menu
          Divider()
          Button("Move to Trash", systemImage: Icon.trash.symbol, role: .destructive, action: trash)
        }
      }
      .alert("This page can't go to Trash", isPresented: Binding(get: { refused != nil }, set: { if !$0 { refused = nil } })) {
        Button("OK", role: .cancel) {}
      } message: {
        Text(refused ?? "")
      }
  }

  private func trash() {
    guard let page else { return }
    if let why = space?.trashRefusal(page) { refused = why } else { Task { await workspace.trash(page) } }
  }
}

extension View {
  fileprivate func trashable<Menu: View>(
    workspace: Workspace, space: SpaceModel?, page: PageID?, @ViewBuilder menu: () -> Menu = { EmptyView() }
  ) -> some View {
    modifier(Trashable(workspace: workspace, space: space, page: page, menu: menu()))
  }
}
