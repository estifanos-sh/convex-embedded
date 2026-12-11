import ConvexMobile
import SwiftUI

/// Home: what needs the person first, in plain words, then the spaces, favorites and recent pages.
/// Its subtitle says how sync stands only while there is something to say; search and compose are
/// the glass bar at the bottom.
struct HomeScreen: View {
  let app: AppModel
  let workspace: Workspace
  @State private var search: Search?

  var body: some View {
    Group {
      if let search, !search.query.trimmingCharacters(in: .whitespaces).isEmpty {
        SearchResults(workspace: workspace, search: search)
      } else {
        list
      }
    }
    .navigationTitle("Notes")
    .navigationSubtitle(Phase.words(app.connection, linked: links(app.session)) ?? "")
    .searchable(text: Binding(get: { search?.query ?? "" }, set: { search?.query = $0 }), prompt: "Search")
    .toolbar {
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
      ToolbarSpacer(.fixed, placement: .bottomBar)
      ToolbarItem(placement: .bottomBar) { ComposeMenu(workspace: workspace) }
    }
    .onAppear {
      if search == nil { search = Search(workspace: workspace) }
    }
  }

  private var list: some View {
    List {
      notices
      Section {
        spaces
      } header: {
        Header("Spaces")
      }
      if !workspace.pins.results.isEmpty {
        Section {
          ForEach(workspace.pins.results) { page in
            PageLine(workspace: workspace, page: page)
          }
        } header: {
          Header("Favorites")
        }
      }
      if !workspace.recent.results.isEmpty {
        Section {
          ForEach(workspace.recent.results) { visit in
            PageLine(workspace: workspace, page: visit.page)
          }
        } header: {
          Header("Recent")
        }
      }
      Section {
        Button {
          workspace.show(.trash)
        } label: {
          HStack {
            Text("Trash").foregroundStyle(Theme.contentPrimary)
            Spacer()
            Chevron()
          }
          .contentShape(.rect)
        }
        .buttonStyle(.plain)
      }
    }
    .grouped()
  }

  @ViewBuilder private var notices: some View {
    let refused = workspace.refused
    let failure = workspace.failure
    let locked = workspace.lock == .locked
    if refused != nil || failure != nil || locked {
      Section {
        if let refused {
          Notice(
            title: "Your edit to \(refused.title) wasn't saved",
            detail: "\(refused.reason) It's kept in the page's history.", unread: true
          ) {
            workspace.refused = nil
            workspace.show(.page(refused.page))
            workspace.page(refused.page)?.history = true
          }
          .swipeActions {
            Button("Dismiss") { workspace.refused = nil }.tint(Theme.contentSecondary)
          }
        }
        if locked {
          Notice(
            title: "This \(Device.model) can't open private spaces yet",
            detail: "Add it from a device that already has your notes."
          ) { workspace.show(.devices) }
        }
        if let failure {
          FailureRow(message: failure) { workspace.failure = nil }
        }
      }
      .paper()
    }
  }

  @ViewBuilder private var spaces: some View {
    if workspace.spaces.status == .loadingFirstPage {
      if let failed = workspace.spaces.failed {
        if let kind = SealedState.of(failed, lock: workspace.lock) {
          SealedState(kind: kind).paper()
        } else {
          FailureRow(message: failed.message) { workspace.spaces.reopen() }.paper()
        }
      } else {
        ProgressView().frame(maxWidth: .infinity).paper()
      }
    } else if workspace.ordered.isEmpty {
      VStack(alignment: .leading, spacing: Theme.spaceSm) {
        Text("No spaces yet").font(.body).foregroundStyle(Theme.contentPrimary)
        Text("A space holds pages. Share it, or keep it to your own devices.")
          .font(.subheadline).foregroundStyle(Theme.contentSecondary)
        HStack(spacing: Theme.spaceSm) {
          Button("New space") { workspace.sheet = .newSpace }
            .buttonStyle(Ink(compact: true))
          Button("Scan to join") { workspace.sheet = .scan(.join) }
            .buttonStyle(Quiet())
        }
        .padding(.top, Theme.spaceXs)
      }
      .padding(.vertical, Theme.spaceXs)
      .paper()
    } else {
      ForEach(workspace.ordered) { space in
        SpaceLine(workspace: workspace, space: space)
      }
    }
  }
}

/// A space in Home's list: its name, and its page count once every page has arrived; until then
/// the system's indicator, never a count that grows.
private struct SpaceLine: View {
  let workspace: Workspace
  let space: SpaceModel

  var body: some View {
    Button {
      workspace.show(.space(space.id))
    } label: {
      HStack(spacing: Theme.spaceSm) {
        Text(space.name).foregroundStyle(Theme.contentPrimary).lineLimit(1)
        Spacer(minLength: Theme.spaceSm)
        trailing
        Chevron()
      }
      .contentShape(.rect)
    }
    .buttonStyle(.plain)
    .paper()
  }

  @ViewBuilder private var trailing: some View {
    if let failed = space.pages.failed, SealedState.of(failed, lock: workspace.lock) == .locked {
      Text("Locked").foregroundStyle(Theme.contentSecondary)
    } else if space.pages.status == .exhausted {
      Text("\(space.count)").foregroundStyle(Theme.contentSecondary).monospacedDigit()
    } else {
      ProgressView().controlSize(.small)
    }
  }
}

extension SpaceModel {
  /// The pages the space holds outside Trash, its home page aside.
  var count: Int { pages.results.count { $0.trashedAt == nil && $0.id != home } }
}

extension PageRow {
  /// The name with its emoji, as a list shows it.
  var label: String { icon.map { $0.isEmpty ? shown : "\($0) \(shown)" } ?? shown }
}

/// A favorite or recent page: its name, and when it was last edited and where.
private struct PageLine: View {
  let workspace: Workspace
  let page: PageRow

  var body: some View {
    Button {
      workspace.show(.page(page.id))
    } label: {
      VStack(alignment: .leading, spacing: 2) {
        Text(page.label).foregroundStyle(Theme.contentPrimary).lineLimit(1)
        Text(detail).font(.subheadline).foregroundStyle(Theme.contentSecondary).lineLimit(1)
      }
      .frame(maxWidth: .infinity, alignment: .leading)
      .contentShape(.rect)
    }
    .buttonStyle(.plain)
    .paper()
  }

  private var detail: String {
    let edited = "Edited \(relative(page.updatedAt))"
    guard let space = workspace.space(page.space) else { return edited }
    return "\(edited) in \(space.name)"
  }
}

/// Compose: a new page in a space this account edits, or a new space.
struct ComposeMenu: View {
  let workspace: Workspace
  var space: SpaceModel?

  var body: some View {
    if let space {
      Button("New page", systemImage: Icon.compose.symbol) {
        Task { await workspace.create(in: space, under: nil) }
      }
      .disabled(!space.editable)
    } else {
      Menu("New", systemImage: Icon.compose.symbol) {
        ForEach(workspace.ordered.filter(\.editable)) { space in
          Button("Page in \(space.name)") {
            Task { await workspace.create(in: space, under: nil) }
          }
        }
        Divider()
        Button("New space") { workspace.sheet = .newSpace }
        Button("Scan to join", systemImage: Icon.scanCode.symbol) { workspace.sheet = .scan(.join) }
      }
    }
  }
}

/// One space: its home page, then its page tree, each row indented under its parent. A tap opens a
/// page; dropping one page on another moves it inside.
struct SpaceScreen: View {
  let workspace: Workspace
  let space: SpaceModel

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
        Section { FailureRow(message: failure) { workspace.failure = nil } }.paper()
      }
    }
    .grouped()
    .navigationTitle(space.name)
    .toolbar {
      ToolbarItem(placement: .topBarTrailing) {
        Button("Share", systemImage: "person.2") { workspace.sheet = .share(space.id) }
      }
      ToolbarSpacer(.flexible, placement: .bottomBar)
      ToolbarItem(placement: .bottomBar) { ComposeMenu(workspace: workspace, space: space) }
    }
  }

  @ViewBuilder private var content: some View {
    if let failed = space.pages.failed, space.pages.status == .loadingFirstPage {
      if let kind = SealedState.of(failed, lock: workspace.lock) {
        SealedState(kind: kind).paper()
      } else {
        FailureRow(message: failed.message) { space.reopen() }.paper()
      }
    } else if space.pages.status != .exhausted {
      ProgressView().frame(maxWidth: .infinity).paper()
    } else {
      if let home = space.home {
        Button {
          workspace.push(.page(home))
        } label: {
          HStack {
            Text("Home").foregroundStyle(Theme.contentPrimary)
            Spacer()
            Chevron()
          }
          .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .paper()
      }
      ForEach(space.tree.rows.filter { $0.row != nil }) { row in
        TreeLine(workspace: workspace, space: space, row: row)
      }
    }
  }
}

/// One row of a space's page tree: indented a step a level, a disclosure where it has subpages.
private struct TreeLine: View {
  let workspace: Workspace
  let space: SpaceModel
  let row: Tree.Row
  @State private var targeted = false

  var body: some View {
    let open = !space.collapsed.contains(row.page)
    let favorite = workspace.pinned.contains(row.page)
    Button {
      workspace.push(.page(row.page))
    } label: {
      HStack(spacing: Theme.spaceSm) {
        if row.children {
          Button {
            withAnimation(.snappy) {
              if open { space.collapsed.insert(row.page) } else { space.collapsed.remove(row.page) }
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
        }
        Text(row.row?.label ?? "Untitled").foregroundStyle(Theme.contentPrimary).lineLimit(1)
        Spacer(minLength: 0)
        Chevron()
      }
      .padding(.leading, CGFloat(row.depth) * Theme.layoutIndent + (row.children ? 0 : 28))
      .contentShape(.rect)
    }
    .buttonStyle(.plain)
    .listRowBackground(targeted ? Theme.backgroundTertiary : Theme.backgroundSecondary)
    .draggable(row.page)
    .dropDestination(for: String.self) { dropped, _ in
      guard let page = dropped.first, page != row.page else { return false }
      Task { await workspace.move(page, onto: row.page, .inside, in: space) }
      return true
    } isTargeted: { targeted = $0 }
    .contextMenu {
      if space.editable {
        Button("New page inside", systemImage: Icon.new.symbol) {
          Task { await workspace.create(in: space, under: row.page) }
        }
      }
      Button(
        favorite ? "Remove from Favorites" : "Add to Favorites",
        systemImage: favorite ? Icon.favorited.symbol : Icon.favorite.symbol
      ) {
        Task { await workspace.toggleFavorite(row.page) }
      }
      if space.editable {
        if row.depth > 0 {
          Button("Move to top level", systemImage: "arrow.up.left") {
            Task { await workspace.lift(row.page, in: space) }
          }
        }
        Divider()
        Button("Move to Trash", systemImage: Icon.trash.symbol, role: .destructive) {
          Task { await workspace.trash(row.page) }
        }
      }
    }
    .swipeActions(edge: .leading) {
      Button(favorite ? "Unfavorite" : "Favorite", systemImage: favorite ? Icon.favorited.symbol : Icon.favorite.symbol) {
        Task { await workspace.toggleFavorite(row.page) }
      }
      .tint(Theme.accentBase)
    }
    .swipeActions(edge: .trailing) {
      if space.editable {
        Button("Trash", systemImage: Icon.trash.symbol, role: .destructive) {
          Task { await workspace.trash(row.page) }
        }
      }
    }
  }
}
