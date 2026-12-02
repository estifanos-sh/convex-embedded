import ConvexMobile
import SwiftUI

/// Sign-in, then the workspace.
struct RootScreen: View {
  let app: AppModel

  var body: some View {
    ZStack {
      Theme.backgroundPrimary.ignoresSafeArea()
      if let workspace = app.workspace {
        WorkspaceScreen(app: app, workspace: workspace)
          .transition(.opacity)
      } else if app.auth == .restoring {
        LoadingState()
      } else {
        SignInScreen(app: app).transition(.opacity)
      }
    }
    .animation(.easeOut(duration: Theme.motionStandard), value: app.workspace == nil)
  }
}

/// The demo's sign-in: a name, signed on this device. A second device signing in as the same
/// name is locked until one of that name's devices adds it.
private struct SignInScreen: View {
  let app: AppModel
  @State private var name = ""
  @FocusState private var focused: Bool

  var body: some View {
    VStack(spacing: Theme.spaceXxl) {
      Spacer()
      VStack(spacing: Theme.spaceSm) {
        Image(.space)
          .font(.system(size: 40, weight: .medium))
          .foregroundStyle(Theme.accentBase)
          .padding(.bottom, Theme.spaceSm)
        Text("Notes")
          .font(.figtree(Theme.sizeDisplay, .bold)).foregroundStyle(Theme.contentPrimary)
          .tracking(Theme.sizeDisplay * Theme.trackingDisplay)
        Text("A workspace that works offline and syncs across your devices.")
          .font(.figtree(Theme.sizeBody)).foregroundStyle(Theme.contentSecondary)
          .multilineTextAlignment(.center)
          .fixedSize(horizontal: false, vertical: true)
      }
      VStack(spacing: Theme.spaceMd) {
        TextField("Your name", text: $name)
          .font(.figtree(Theme.sizeText))
          .textContentType(.name)
          .autocorrectionDisabled()
          .submitLabel(.go)
          .focused($focused)
          .onSubmit(submit)
          .padding(.horizontal, Theme.spaceMd)
          .frame(height: 48)
          .background(Theme.backgroundInset, in: RoundedRectangle(cornerRadius: Theme.radiusSmall, style: .continuous))
        Button(action: submit) {
          Group {
            if app.auth == .signingIn { ProgressView().tint(Theme.contentOnAccent) } else { Text("Continue") }
          }
          .font(.figtree(Theme.sizeLabel, .semibold))
          .frame(maxWidth: .infinity, minHeight: 48)
        }
        .buttonStyle(.borderedProminent)
        .disabled(name.trimmingCharacters(in: .whitespaces).isEmpty || app.auth == .signingIn)
        if let failure = app.signInFailure {
          ErrorBanner(message: failure) { app.signInFailure = nil }
        }
        Text("This demo signs in by name on the device. Your private spaces stay encrypted to your devices.")
          .font(.figtree(Theme.sizeFootnote)).foregroundStyle(Theme.contentTertiary)
          .multilineTextAlignment(.center)
          .fixedSize(horizontal: false, vertical: true)
      }
      .frame(maxWidth: 360)
      Spacer()
      Spacer()
    }
    .padding(Theme.spaceXxl)
    .onAppear { focused = true }
  }

  private func submit() {
    Task { await app.signIn(name) }
  }
}

/// The workspace in its size class: on a wide screen the sidebar beside the page, on a phone a
/// stack that starts at the sidebar's content.
private struct WorkspaceScreen: View {
  let app: AppModel
  @Bindable var workspace: Workspace
  @Environment(\.horizontalSizeClass) private var size

  var body: some View {
    Group {
      if size == .regular {
        NavigationSplitView {
          Sidebar(app: app, workspace: workspace, wide: true)
            .navigationSplitViewColumnWidth(min: Theme.layoutSidebarMin, ideal: Theme.layoutSidebar, max: Theme.layoutSidebarMax)
        } detail: {
          NavigationStack {
            Detail(app: app, workspace: workspace, route: workspace.detail)
          }
        }
      } else {
        NavigationStack(path: $workspace.path) {
          Sidebar(app: app, workspace: workspace, wide: false)
            .navigationDestination(for: Route.self) { route in
              Detail(app: app, workspace: workspace, route: route)
            }
        }
      }
    }
    .overlay(alignment: .top) {
      if let refused = workspace.refused {
        RefusedBanner(refused: refused) {
          workspace.refused = nil
          workspace.show(.page(refused.page))
          workspace.page(refused.page)?.history = true
        } dismiss: {
          workspace.refused = nil
        }
        .transition(.move(edge: .top).combined(with: .opacity))
      }
    }
    .animation(.easeOut(duration: Theme.motionStandard), value: workspace.refused)
    .sheet(item: $workspace.sheet) { sheet in
      switch sheet {
      case .newSpace: NewSpaceSheet(workspace: workspace)
      case .share(let id):
        if let space = workspace.space(id) { ShareSheet(workspace: workspace, space: space) }
      case .search(let query): SearchScreen(workspace: workspace, query: query)
      case .scan(let scanning): ScanSheet(workspace: workspace, scanning: scanning)
      }
    }
  }
}

/// The page, Trash, Settings or Devices a route names.
struct Detail: View {
  let app: AppModel
  let workspace: Workspace
  let route: Route?

  var body: some View {
    switch route {
    case .page(let id)?:
      if let page = workspace.page(id) {
        PageScreen(app: app, workspace: workspace, page: page).id(id)
      } else {
        LoadingState().background(Theme.backgroundSecondary)
      }
    case .trash?: TrashScreen(workspace: workspace)
    case .settings?: SettingsScreen(app: app, workspace: workspace)
    case .devices?: DevicesScreen(workspace: workspace)
    case nil:
      EmptyState(icon: .page, title: "No page open", message: "Choose a page in the sidebar, or start a new one.")
        .background(Theme.backgroundSecondary)
    }
  }
}

/// A new space: its name, and whether it is shared or private.
private struct NewSpaceSheet: View {
  let workspace: Workspace
  @Environment(\.dismiss) private var dismiss
  @State private var title = ""
  @State private var kind = SpaceKind.shared
  @State private var busy = false

  var body: some View {
    NavigationStack {
      Form {
        Section {
          TextField("Name", text: $title).font(.figtree(Theme.sizeText))
        }
        Section {
          Picker("Kind", selection: $kind) {
            Label("Shared", systemImage: Icon.shared.symbol).tag(SpaceKind.shared)
            Label("Private", systemImage: Icon.locked.symbol).tag(SpaceKind.private)
          }
          .pickerStyle(.inline)
          .labelsHidden()
        } footer: {
          Text(
            kind == .private
              ? "A private space is end-to-end encrypted: its pages, blocks and files are readable only on its members' devices."
              : "Members you invite see each other's edits live and merge offline edits."
          )
          .font(.figtree(Theme.sizeFootnote))
        }
      }
      .scrollContentBackground(.hidden)
      .background(Theme.backgroundPrimary)
      .navigationTitle("New space")
      .navigationBarTitleDisplayMode(.inline)
      .toolbar {
        ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
        ToolbarItem(placement: .confirmationAction) {
          Button("Create") {
            busy = true
            Task {
              if await workspace.create(kind, title: title.trimmingCharacters(in: .whitespaces)) { dismiss() }
              busy = false
            }
          }
          .disabled(title.trimmingCharacters(in: .whitespaces).isEmpty || busy)
        }
      }
    }
    .presentationDetents([.medium])
  }
}
