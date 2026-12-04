import ConvexMobile
import SwiftUI

/// The workspace's sidebar (arch/demo-workspace.md §8.2): this device's favorites and recent
/// pages, each space with its page tree, then Trash and Settings. Its bar has no title: the account
/// and the status glyph lead, compose trails, and the search field below them replaces the list
/// with what it finds. On a phone it is the stack's root list.
struct Sidebar: View {
  let app: AppModel
  let workspace: Workspace
  let wide: Bool
  @State private var search: Search?

  var body: some View {
    Group {
      if let search, !search.query.trimmingCharacters(in: .whitespaces).isEmpty {
        SearchResults(workspace: workspace, search: search, field: false) {}
      } else {
        list
      }
    }
    .searchable(
      text: Binding(get: { search?.query ?? "" }, set: { search?.query = $0 }),
      placement: .navigationBarDrawer(displayMode: .always), prompt: "Search"
    )
    .navigationTitle("")
    .navigationBarTitleDisplayMode(.inline)
    .toolbar {
      ToolbarItemGroup(placement: .topBarLeading) {
        AccountMenu(app: app, workspace: workspace)
        StatusGlyph(connection: app.connection, session: app.session)
      }
      ToolbarItem(placement: .topBarTrailing) {
        ComposeMenu(workspace: workspace)
      }
    }
    .onAppear {
      if search == nil { search = Search(workspace: workspace) }
    }
  }

  private var list: some View {
    List {
      if workspace.lock == .locked || workspace.failure != nil {
        Section {
          if workspace.lock == .locked {
            LockedRow { workspace.show(.devices) }
          }
          if let failure = workspace.failure {
            ErrorBanner(message: failure) { workspace.failure = nil }
              .listRowSeparator(.hidden)
          }
        }
        .listRowBackground(Color.clear)
      }
      if !workspace.pins.results.isEmpty {
        Section {
          ForEach(workspace.pins.results) { page in
            PageLink(workspace: workspace, page: page.id, title: page.shown, icon: page.icon, wide: wide)
          }
        } header: {
          SectionTitle("Favorites")
        }
      }
      if !workspace.recent.results.isEmpty {
        Section {
          ForEach(workspace.recent.results) { visit in
            PageLink(workspace: workspace, page: visit.page.id, title: visit.page.shown, icon: visit.page.icon, wide: wide)
          }
        } header: {
          SectionTitle("Recent")
        }
      }
      spaces
      Section {
        Button {
          workspace.sheet = .newSpace
        } label: {
          RowLabel(icon: .new, title: "New space", wide: wide)
        }
        .modifier(SidebarRow(wide: wide))
        Button {
          workspace.show(.trash)
        } label: {
          RowLabel(icon: .trash, title: "Trash", wide: wide, selected: wide && workspace.detail == .trash)
        }
        .modifier(SidebarRow(wide: wide))
        Button {
          workspace.show(.settings)
        } label: {
          RowLabel(icon: .settings, title: "Settings", wide: wide, selected: wide && workspace.detail == .settings)
        }
        .modifier(SidebarRow(wide: wide))
      }
    }
    .modifier(ListLook(wide: wide))
    .scrollContentBackground(.hidden)
    .background(Theme.backgroundPrimary)
  }

  @ViewBuilder private var spaces: some View {
    if workspace.spaces.status == .loadingFirstPage {
      Section {
        if let failed = workspace.spaces.failed {
          if let kind = SealedState.of(failed, lock: workspace.lock) {
            SealedState(kind: kind)
          } else {
            ErrorBanner(message: failed.message) { workspace.spaces.reopen() }
          }
        } else {
          ProgressView().frame(maxWidth: .infinity)
        }
      }
      .listRowBackground(Color.clear)
    } else if workspace.ordered.isEmpty {
      Section {
        EmptyState(
          icon: .space, title: "No spaces yet", message: "A space holds pages. Share it, or keep it private.",
          action: ("New space", { workspace.sheet = .newSpace })
        )
        .frame(height: 240)
      }
      .listRowBackground(Color.clear)
    } else {
      ForEach(workspace.ordered) { space in
        SpaceSection(workspace: workspace, space: space, wide: wide)
      }
    }
  }
}

/// The sidebar list on a wide screen, inset grouped on a phone.
private struct ListLook: ViewModifier {
  let wide: Bool

  func body(content: Content) -> some View {
    if wide { content.listStyle(.sidebar) } else { content.listStyle(.insetGrouped) }
  }
}

/// A phone's sidebar row: the touch height alone, with no rule between rows, as the web's and
/// Android's sidebars set them.
private struct SidebarRow: ViewModifier {
  let wide: Bool

  func body(content: Content) -> some View {
    if wide {
      content
    } else {
      content
        .listRowInsets(EdgeInsets(top: 0, leading: Theme.spaceXl, bottom: 0, trailing: Theme.spaceXl))
        .listRowSeparator(.hidden)
    }
  }
}

/// A section header as the sidebar sets it: sentence case, caption medium, tertiary ink.
struct SectionTitle: View {
  let text: String

  init(_ text: String) { self.text = text }

  var body: some View {
    Text(text)
      .font(.figtree(Theme.sizeCaption, .medium))
      .foregroundStyle(Theme.contentTertiary)
      .textCase(nil)
  }
}

/// The bar's account: its avatar, a menu of Settings, Devices and Sign out.
private struct AccountMenu: View {
  let app: AppModel
  let workspace: Workspace

  var body: some View {
    Menu {
      Section(workspace.name) {
        Button("Settings", systemImage: Icon.settings.symbol) { workspace.show(.settings) }
        Button("Devices", systemImage: Icon.devices.symbol) { workspace.show(.devices) }
      }
      Button("Sign out", systemImage: Icon.signOut.symbol, role: .destructive) {
        Task { await app.signOut() }
      }
    } label: {
      Avatar(name: workspace.name, size: 28)
    }
    .accessibilityLabel("Account, \(workspace.name)")
  }
}

/// The bar's compose: a new page in a space this account edits, or a new space.
private struct ComposeMenu: View {
  let workspace: Workspace

  var body: some View {
    Menu {
      ForEach(workspace.ordered.filter(\.editable)) { space in
        Button("Page in \(space.name)", systemImage: Icon.page.symbol) {
          Task { await workspace.create(in: space, under: nil) }
        }
      }
      Button("Space", systemImage: Icon.space.symbol) { workspace.sheet = .newSpace }
    } label: {
      Image(.compose)
    }
    .accessibilityLabel("New")
  }
}

/// The sidebar's prompt while this device is locked: shared spaces stay usable behind it.
private struct LockedRow: View {
  let open: () -> Void

  var body: some View {
    Button(action: open) {
      HStack(spacing: Theme.spaceSm) {
        Image(.sealed).foregroundStyle(Theme.statusSealed)
        VStack(alignment: .leading, spacing: 2) {
          Text("This device is locked").font(.figtree(Theme.sizeLabel, .medium)).foregroundStyle(Theme.contentPrimary)
          Text("Add it from one of your devices to read private spaces.")
            .font(.figtree(Theme.sizeFootnote)).foregroundStyle(Theme.contentSecondary)
        }
        Spacer(minLength: 0)
        Image(.disclosure).font(.system(size: 12, weight: .semibold)).foregroundStyle(Theme.contentTertiary)
      }
      .padding(Theme.spaceMd)
      .background(Theme.statusBackgroundSealed, in: RoundedRectangle(cornerRadius: Theme.radiusSmall, style: .continuous))
    }
    .buttonStyle(.plain)
  }
}

/// A sidebar row's icon and label, at the size class's row height.
struct RowLabel: View {
  let icon: Icon
  let title: String
  let wide: Bool
  var selected = false

  var body: some View {
    HStack(spacing: Theme.spaceSm) {
      Image(icon)
        .font(.system(size: Theme.iconMd - 4))
        .foregroundStyle(Theme.contentSecondary)
        .frame(width: Theme.iconMd)
      Text(title).font(.figtree(Theme.sizeLabel, .medium)).foregroundStyle(Theme.contentPrimary)
      Spacer(minLength: 0)
    }
    .frame(minHeight: wide ? Theme.layoutRow : Theme.layoutTouchIos)
    .contentShape(Rectangle())
    .listRowBackground(selected ? Theme.backgroundSelected : Color.clear)
  }
}

/// A page's icon: its emoji, or the page glyph.
struct PageIcon: View {
  let icon: String?
  var size: CGFloat = Theme.iconMd

  var body: some View {
    if let icon, !icon.isEmpty {
      Text(icon).font(.system(size: size - 2)).frame(width: size, height: size)
    } else {
      Image(.page)
        .font(.system(size: size - 4))
        .foregroundStyle(Theme.contentTertiary)
        .frame(width: size, height: size)
    }
  }
}

/// A favorite or recent page: a tap opens it.
private struct PageLink: View {
  let workspace: Workspace
  let page: String
  let title: String
  let icon: String?
  let wide: Bool

  var body: some View {
    Button {
      workspace.show(.page(page))
    } label: {
      HStack(spacing: Theme.spaceSm) {
        PageIcon(icon: icon)
        Text(title).font(.figtree(Theme.sizeLabel, .medium)).foregroundStyle(Theme.contentPrimary).lineLimit(1)
        Spacer(minLength: 0)
      }
      .frame(minHeight: wide ? Theme.layoutRow : Theme.layoutTouchIos)
      .contentShape(Rectangle())
    }
    .buttonStyle(.plain)
    .listRowBackground(wide && workspace.detail == .page(page) ? Theme.backgroundSelected : Color.clear)
    .modifier(SidebarRow(wide: wide))
  }
}

/// One space: its header, which opens its home page, then its page tree.
private struct SpaceSection: View {
  let workspace: Workspace
  let space: SpaceModel
  let wide: Bool

  var body: some View {
    Section {
      if let home = space.home {
        Button {
          workspace.show(.page(home))
        } label: {
          HStack(spacing: Theme.spaceSm) {
            PageIcon(icon: space.entry.home?.icon)
            Text("Home").font(.figtree(Theme.sizeLabel, .medium)).foregroundStyle(Theme.contentPrimary)
            Spacer(minLength: 0)
          }
          .frame(minHeight: wide ? Theme.layoutRow : Theme.layoutTouchIos)
          .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .listRowBackground(wide && workspace.detail == .page(home) ? Theme.backgroundSelected : Color.clear)
        .modifier(SidebarRow(wide: wide))
      }
      if let failed = space.pages.failed, space.pages.status == .loadingFirstPage {
        if let kind = SealedState.of(failed, lock: workspace.lock) {
          SealedState(kind: kind)
        } else {
          ErrorBanner(message: failed.message) { space.reopen() }
        }
      } else if space.pages.status == .loadingFirstPage {
        ProgressView().frame(maxWidth: .infinity)
      } else {
        ForEach(space.tree.rows.filter { $0.row != nil }) { row in
          TreeRowView(workspace: workspace, space: space, row: row, wide: wide)
        }
      }
    } header: {
      HStack(spacing: Theme.spaceXs) {
        Image(space.kind == .private ? Icon.locked : Icon.space)
          .font(.system(size: 11, weight: .semibold))
          .foregroundStyle(space.kind == .private ? Theme.statusSealed : Theme.contentTertiary)
        SectionTitle(space.name)
        Spacer()
        Menu {
          if space.editable {
            Button("New page", systemImage: Icon.new.symbol) {
              Task { await workspace.create(in: space, under: nil) }
            }
          }
          Button("Share", systemImage: Icon.invite.symbol) { workspace.sheet = .share(space.id) }
        } label: {
          Image(.more).font(.system(size: 13, weight: .semibold)).foregroundStyle(Theme.contentTertiary)
            .frame(width: 28, height: 28)
        }
        .accessibilityLabel("Space actions")
        if space.editable {
          Button {
            Task { await workspace.create(in: space, under: nil) }
          } label: {
            Image(.new).font(.system(size: 13, weight: .semibold)).foregroundStyle(Theme.contentTertiary)
              .frame(width: 28, height: 28)
          }
          .accessibilityLabel("New page in \(space.name)")
        }
      }
    }
  }
}

/// One row of a space's page tree: 16 of indent a level, a disclosure that rotates, the page's
/// icon and name. Dropping another page on it moves that page inside it.
private struct TreeRowView: View {
  let workspace: Workspace
  let space: SpaceModel
  let row: Tree.Row
  let wide: Bool
  @State private var targeted = false

  var body: some View {
    let open = !space.collapsed.contains(row.page)
    let favorite = workspace.pinned.contains(row.page)
    Button {
      workspace.show(.page(row.page))
    } label: {
      HStack(spacing: Theme.spaceXs) {
        Color.clear.frame(width: CGFloat(row.depth) * Theme.layoutIndent, height: 1)
        Button {
          withAnimation(.easeOut(duration: Theme.motionStandard)) {
            if open { space.collapsed.insert(row.page) } else { space.collapsed.remove(row.page) }
          }
        } label: {
          Image(.disclosure)
            .font(.system(size: 10, weight: .semibold))
            .foregroundStyle(Theme.contentTertiary)
            .rotationEffect(.degrees(open ? 90 : 0))
            .frame(width: Theme.iconSm, height: Theme.iconSm)
            .opacity(row.children ? 1 : 0)
        }
        .buttonStyle(.plain)
        .disabled(!row.children)
        .accessibilityLabel(open ? "Collapse" : "Expand")
        PageIcon(icon: row.row?.icon)
        Text(row.row?.shown ?? "Untitled")
          .font(.figtree(Theme.sizeLabel, .medium)).foregroundStyle(Theme.contentPrimary)
          .lineLimit(1)
        Spacer(minLength: 0)
      }
      .frame(minHeight: wide ? Theme.layoutRow : Theme.layoutTouchIos)
      .contentShape(Rectangle())
    }
    .buttonStyle(.plain)
    .listRowBackground(
      targeted
        ? Theme.backgroundSelected
        : wide && workspace.detail == .page(row.page) ? Theme.backgroundSelected : Color.clear
    )
    .modifier(SidebarRow(wide: wide))
    .draggable(row.page)
    .dropDestination(for: String.self) { dropped, _ in
      guard let page = dropped.first, page != row.page else { return false }
      Task { await workspace.move(page, onto: row.page, .inside, in: space) }
      return true
    } isTargeted: { targeted = $0 }
    .contextMenu {
      if space.editable {
        Button("New subpage", systemImage: Icon.new.symbol) {
          Task { await workspace.create(in: space, under: row.page) }
        }
      }
      Button(favorite ? "Remove from Favorites" : "Add to Favorites", systemImage: favorite ? Icon.favorited.symbol : Icon.favorite.symbol) {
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
