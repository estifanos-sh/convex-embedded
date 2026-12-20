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
      Section { spaces }
      Favorites(workspace: workspace)
      Recent(workspace: workspace)
    }
    .grouped()
  }

  @ViewBuilder private var notices: some View {
    let refused = workspace.refused
    let failure = workspace.failure
    if refused != nil || failure != nil {
      Section {
        if let refused {
          Notice(
            title: "Your edit to \(refused.page.shown) wasn't saved",
            detail: "\(refused.refusal.why) It's kept in the page's history.", unread: true,
            code: refused.refusal.unexplained
          ) {
            workspace.show(.page(refused.page.id, refused.page.space))
            workspace.page(refused.page.id, in: refused.page.space)?.history = true
          }
        }
        if let failure {
          FailureRow(failure: failure) { workspace.failure = nil }
        }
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
/// space; set `asking` to the space to ask.
struct EndingSpace: ViewModifier {
  let workspace: Workspace
  @Binding var asking: SpaceModel?

  func body(content: Content) -> some View {
    let owner = asking?.role == .owner
    content.confirmationDialog(
      owner ? "Delete \(asking?.name ?? "")?" : "Leave \(asking?.name ?? "")?",
      isPresented: Binding(get: { asking != nil }, set: { if !$0 { asking = nil } }),
      titleVisibility: .visible, presenting: asking
    ) { space in
      Button(owner ? "Delete space" : "Leave space", role: .destructive) { Task { await workspace.end(space) } }
    } message: { _ in
      Text(
        owner
          ? "Its pages, comments and files are deleted for everyone in it, right away. This can't be undone."
          : "Its pages leave your devices, and you stop getting its changes. An owner can invite you back.")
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

  var body: some View {
    List {
      Section {
        content
      } footer: {
        if space.kind == .private {
          Footer("Sealed. These pages open only on members' own devices.")
        }
      }
      if let failure = workspace.failure {
        Section { FailureRow(failure: failure) { workspace.failure = nil } }
      }
    }
    .grouped()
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
  }

  @ViewBuilder private var content: some View {
    let top = space.level(nil)
    if let failed = top.failed {
      if let kind = SealedState.of(failed, lock: workspace.lock) {
        SealedState(kind: kind)
      } else {
        FailureRow(failure: failed) { space.reopen() }
      }
    } else if top.status == .loadingFirstPage {
      ProgressView().frame(maxWidth: .infinity)
    } else {
      let items = space.tree
      if items.isEmpty {
        ContentUnavailableView {
          Label("No pages yet", systemImage: Icon.page.symbol)
        } description: {
          Text(space.editable ? "New page starts one, and everyone in the space sees it." : "Pages appear here once a member writes one.")
        }
      }
      ForEach(items) { item in
        TreeLine(workspace: workspace, space: space, item: item)
      }
      .onMove { from, to in
        guard let source = from.first, case .page(let moved) = items[source] else { return }
        let rows = items.compactMap { item -> TreeRow? in
          if case .page(let row) = item { row } else { nil }
        }
        guard let last = rows.last else { return }
        let (target, place): (TreeRow, Drop) =
          if to < items.count, case .page(let row) = items[to] { (row, .before) } else { (last, .after) }
        Task { await workspace.move(moved.id, onto: target, place) }
      }
      .moveDisabled(!space.editable)
    }
  }
}

/// One row of a space's page tree: a page indented a step a level, its disclosure showing the
/// level under it, or the row that reads a level's next page. Every item is this one row shape, so
/// the list counts its rows from the row's type instead of building each of its items on every
/// update, as a `switch` between row shapes makes it do.
private struct TreeLine: View {
  let workspace: Workspace
  let space: SpaceModel
  let item: TreeItem
  #if DRILL
  @Environment(\.rendered) private var rendered
  #endif

  var body: some View {
    #if DRILL
    let _ = rendered?.count("tree")
    #endif
    let row: TreeRow? = if case .page(let row) = item { row } else { nil }
    let favorite = row.map { workspace.pinned.contains($0.id) } ?? false
    Button(action: activate) { label }
      .buttonStyle(.plain)
      .disabled(waiting)
      .moveDisabled(row == nil || !space.editable)
      .swipeActions(edge: .leading) {
        if let page = row?.id {
          Button(
            favorite ? "Remove from Favorites" : "Add to Favorites",
            systemImage: favorite ? Icon.favorited.symbol : Icon.favorite.symbol
          ) {
            Task { await workspace.toggleFavorite(page) }
          }
          .labelStyle(.iconOnly)
          .tint(.orange)
        }
      }
      .trashable(workspace: workspace, space: space, page: row?.id) {
        if let row {
          let page = row.id
          if space.editable {
            Button("New page inside", systemImage: Icon.new.symbol) {
              Task { await workspace.create(in: space, under: page) }
            }
          }
          Button(
            favorite ? "Remove from Favorites" : "Add to Favorites",
            systemImage: favorite ? Icon.favorited.symbol : Icon.favorite.symbol
          ) {
            Task { await workspace.toggleFavorite(page) }
          }
          if space.editable, row.depth > 0 {
            Button("Move to top level", systemImage: "arrow.up.left") {
              Task { await workspace.lift(page) }
            }
          }
        }
      }
  }

  /// A level inside the tree ends above its parent's next sibling, where no scroll reaches an end,
  /// so its row is a button that waits while the level can't read on.
  private var waiting: Bool {
    guard case .more(let parent, let depth) = item, depth > 0 else { return false }
    return space.level(parent).status != .canLoadMore
  }

  private func activate() {
    switch item {
    case .page(let row): workspace.push(.page(row.id, space.id))
    case .more(let parent, let depth): if depth > 0 { space.level(parent).loadMore() }
    }
  }

  @ViewBuilder private var label: some View {
    switch item {
    case .page(let row):
      let page = row.id
      let open = space.expanded.contains(page)
      HStack(spacing: Theme.spaceSm) {
        Button {
          withAnimation(.snappy) {
            if open { space.expanded.remove(page) } else { space.expanded.insert(page) }
          }
        } label: {
          Image(systemName: "chevron.right")
            .font(.footnote.weight(.semibold))
            .foregroundStyle(Theme.contentSecondary)
            .rotationEffect(.degrees(open ? 90 : 0))
            .frame(width: 20, height: 28)
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .accessibilityLabel(open ? "Collapse" : "Expand")
        Text(row.row.label).foregroundStyle(Theme.contentPrimary).lineLimit(1)
        Spacer(minLength: 0)
        Chevron()
      }
      .padding(.leading, CGFloat(row.depth) * Theme.layoutIndent)
      .contentShape(.rect)
    case .more(let parent, let depth):
      // The top level closes the list, so it reads on as its end appears.
      if depth == 0 {
        Further(space.level(parent))
      } else {
        Text("More pages")
          .foregroundStyle(Theme.contentSecondary)
          .padding(.leading, CGFloat(depth) * Theme.layoutIndent + 28)
          .frame(maxWidth: .infinity, alignment: .leading)
          .contentShape(.rect)
      }
    }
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
