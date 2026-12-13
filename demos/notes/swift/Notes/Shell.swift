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
      } else if case .restore = app.auth {
        LoadingState()
      } else {
        SignInScreen(app: app).transition(.opacity)
      }
    }
    .animation(.easeOut(duration: Theme.motionStandard), value: app.workspace == nil)
  }
}

/// Sign-in with a username and a passkey (`convex/auth.ts`): a free username makes an account with
/// a new passkey, a taken one asks for its passkey. The field and its button beside the mosaic on a
/// screen wider than tall, under it on a phone, low within a thumb's reach.
private struct SignInScreen: View {
  let app: AppModel
  @State private var name = ""
  /// Whether the screen, keyboard or not, is wide enough to set the form beside the mosaic.
  @State private var beside = false
  @FocusState private var focused: Bool
  @Environment(\.horizontalSizeClass) private var size
  @Environment(\.scenePhase) private var phase

  private var entered: Bool {
    switch app.auth {
    case .entry, .picked: true
    case .restore, .signedOut, .offered, .unregistered, .signedIn, .exit: false
    }
  }

  /// A chosen passkey had no account here: the field takes a new account's name.
  private var unregistered: Bool {
    if case .unregistered = app.auth { true } else { false }
  }

  var body: some View {
    Group {
      if beside {
        HStack(spacing: 0) {
          form
            .frame(maxWidth: 380)
            .padding(.horizontal, Theme.spaceXxl)
            .containerRelativeFrame(.horizontal) { width, _ in width * 0.44 }
            .frame(maxHeight: .infinity)
          Mosaic(tile: Mosaic.wide)
            .clipShape(.rect(cornerRadius: 22, style: .continuous))
            .padding([.vertical, .trailing], Theme.spaceLg)
        }
      } else {
        VStack(spacing: 0) {
          Mosaic(tile: size == .regular ? Mosaic.wide : Mosaic.phone)
            .clipShape(.rect(cornerRadius: 28, style: .continuous))
            .padding(.horizontal, Theme.spaceMd)
          form
            .frame(maxWidth: 440)
            .padding(.horizontal, Theme.spaceXxl)
            .padding(.top, Theme.spaceXxxl - 4)
            .padding(.bottom, Theme.spaceXl)
        }
      }
    }
    .frame(maxWidth: .infinity, maxHeight: .infinity)
    .background {
      Theme.backgroundPrimary
        .ignoresSafeArea()
        .onGeometryChange(for: Bool.self) { proxy in
          proxy.size.width >= Mosaic.beside && proxy.size.width > proxy.size.height
        } action: { beside = $0 }
    }
    .onAppear { app.offer() }
    .onChange(of: unregistered) { _, now in
      if now { focused = true }
    }
    // The passkey sheet makes the app inactive, never backgrounded, so a chosen passkey's
    // request is never withdrawn under it.
    .onChange(of: phase) { _, now in
      switch now {
      case .active: app.offer()
      case .background: app.withdraw()
      case .inactive: break
      @unknown default: break
      }
    }
  }

  private var form: some View {
    let blank = name.trimmingCharacters(in: .whitespaces).isEmpty
    let failure = app.signInFailure
    return VStack(spacing: Theme.spaceLg) {
      VStack(alignment: .leading, spacing: Theme.spaceSm) {
        TextField("Username", text: $name)
          .textContentType(.username)
          .textInputAutocapitalization(.never)
          .autocorrectionDisabled()
          .submitLabel(.go)
          .focused($focused)
          .onSubmit(submit)
          .disabled(entered)
          .padding(.horizontal, Theme.spaceLg)
          .frame(height: 50)
          .background(Theme.backgroundSecondary, in: .rect(cornerRadius: 12, style: .continuous))
          .overlay {
            RoundedRectangle(cornerRadius: 12, style: .continuous)
              .strokeBorder(failure == nil ? Theme.lineStandard : Theme.contentError)
          }
        if let failure {
          Text(failure)
            .font(.footnote)
            .foregroundStyle(Theme.contentError)
            .padding(.horizontal, Theme.spaceXs)
          if let detail = app.signInDetail { Details(code: detail).padding(.horizontal, Theme.spaceXs) }
        }
      }
      Button(action: submit) {
        HStack(spacing: Theme.spaceSm) {
          if entered { ProgressView().tint(Theme.brandContent) }
          Text(entered ? "Waiting for your passkey…" : "Continue with passkey")
        }
        .frame(maxWidth: .infinity)
      }
      .buttonStyle(.borderedProminent)
      .buttonBorderShape(.capsule)
      .controlSize(.large)
      .tint(Theme.brandBase)
      .disabled(blank)
      .allowsHitTesting(!entered)
    }
  }

  private func submit() {
    guard !entered, !name.trimmingCharacters(in: .whitespaces).isEmpty else { return }
    Task { await app.signIn(name) }
  }
}

/// The workspace in its size class: on a wide screen home beside the page, on a phone a stack that
/// starts at home.
private struct WorkspaceScreen: View {
  let app: AppModel
  @Bindable var workspace: Workspace
  @Environment(\.horizontalSizeClass) private var size

  var body: some View {
    Group {
      if size == .regular {
        NavigationSplitView {
          HomeScreen(app: app, workspace: workspace)
            .navigationSplitViewColumnWidth(min: Theme.layoutSidebarIosMin, ideal: Theme.layoutSidebarIos, max: Theme.layoutSidebarMax)
        } detail: {
          NavigationStack {
            Detail(app: app, workspace: workspace, route: workspace.detail)
          }
        }
      } else {
        NavigationStack(path: $workspace.path) {
          HomeScreen(app: app, workspace: workspace)
            .navigationDestination(for: Route.self) { route in
              Detail(app: app, workspace: workspace, route: route)
            }
        }
      }
    }
    .sheet(item: $workspace.sheet) { sheet in
      switch sheet {
      case .newSpace: NewSpaceSheet(workspace: workspace)
      case .share(let id):
        if let space = workspace.space(id) { ShareSheet(workspace: workspace, space: space) }
      case .search(let query): SearchScreen(workspace: workspace, query: query)
      case .scan(let scanning): ScanSheet(workspace: workspace, scanning: scanning)
      case .approve(let request): ScanSheet(workspace: workspace, scanning: .add, request: request)
      }
    }
    .fullScreenCover(item: Binding(get: { app.invitation }, set: { app.invitation = $0 })) { invitation in
      JoinScreen(app: app, workspace: workspace, invitation: invitation)
    }
  }
}

/// The space, page, Trash, Settings or Devices a route names.
struct Detail: View {
  let app: AppModel
  let workspace: Workspace
  let route: Route?

  var body: some View {
    switch route {
    case .space(let id)?:
      if let space = workspace.space(id) { SpaceScreen(workspace: workspace, space: space) } else { LoadingState() }
    case .page(let id)?:
      if let page = workspace.page(id) {
        PageScreen(app: app, workspace: workspace, page: page).id(id)
      } else {
        LoadingState().background(Theme.backgroundSecondary)
      }
    case .trash?: TrashScreen(workspace: workspace)
    case .settings?: SettingsScreen(app: app, workspace: workspace)
    case .devices?: DevicesScreen(app: app, workspace: workspace)
    case nil:
      EmptyState(title: "No page open", message: "Choose a page, or start a new one.")
        .background(Theme.backgroundSecondary)
    }
  }
}

/// A new space: its name, and who can read it.
private struct NewSpaceSheet: View {
  let workspace: Workspace
  @Environment(\.dismiss) private var dismiss
  @State private var title = ""
  @State private var kind = SpaceKind.shared
  @State private var busy = false

  var body: some View {
    NavigationStack {
      List {
        Section {
          TextField("Name", text: $title)
        }
        Section {
          Picker("Who can read it", selection: $kind) {
            Text("Shared").tag(SpaceKind.shared)
            Text("Sealed").tag(SpaceKind.private)
          }
          .pickerStyle(.inline)
          .labelsHidden()
        } footer: {
          Footer(
            kind == .private
              ? "Pages are sealed on your devices. Only members' own devices can open them, never the server."
              : "Members see each other's edits as they happen, and edits made offline join up later."
          )
        }
      }
      .grouped()
      .navigationTitle("New space")
      .navigationBarTitleDisplayMode(.inline)
      .toolbar {
        ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
        ToolbarItem(placement: .confirmationAction) {
          Button("Create") {
            busy = true
            Task {
              if let space = await workspace.create(kind, title: title.trimmingCharacters(in: .whitespaces)) {
                dismiss()
                workspace.show(.space(space))
              }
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
