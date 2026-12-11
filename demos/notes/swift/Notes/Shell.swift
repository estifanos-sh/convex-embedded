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
/// a new passkey, a taken one asks for its passkey.
private struct SignInScreen: View {
  let app: AppModel
  @State private var name = ""
  @FocusState private var focused: Bool

  private var entered: Bool {
    if case .entry = app.auth { true } else { false }
  }

  var body: some View {
    let blank = name.trimmingCharacters(in: .whitespaces).isEmpty
    VStack(alignment: .leading, spacing: 0) {
      Spacer()
      Text("Sign in")
        .font(.largeTitle.bold())
        .foregroundStyle(Theme.contentPrimary)
      Text("Your pages on every device, online or not.")
        .font(.body).foregroundStyle(Theme.contentSecondary)
        .padding(.top, Theme.spaceXs)
      TextField("Username", text: $name)
        .font(.body)
        .textContentType(.username)
        .textInputAutocapitalization(.never)
        .autocorrectionDisabled()
        .submitLabel(.go)
        .focused($focused)
        .onSubmit(submit)
        .padding(.horizontal, Theme.spaceLg)
        .frame(height: 50)
        .background(Theme.backgroundSecondary, in: RoundedRectangle(cornerRadius: Theme.cornerField, style: .continuous))
        .padding(.top, Theme.spaceXxl)
      Button(action: submit) {
        if entered { ProgressView().tint(Theme.contentOnAccent) } else { Text("Continue with a passkey") }
      }
      .buttonStyle(Ink())
      .disabled(blank || entered)
      .padding(.top, Theme.spaceMd)
      if let failure = app.signInFailure {
        Text(failure).font(.footnote).foregroundStyle(Theme.contentError).padding(.top, Theme.spaceMd)
      }
      Text("A new username makes an account with a passkey on this device; a taken one asks for its passkey.")
        .font(.footnote).foregroundStyle(Theme.contentSecondary)
        .padding(.top, Theme.spaceMd)
      Spacer()
      Spacer()
    }
    .frame(maxWidth: 420)
    .padding(.horizontal, Theme.spaceXl)
    .frame(maxWidth: .infinity)
    .background(Theme.backgroundPrimary)
    .onAppear { focused = true }
  }

  private func submit() {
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
            .navigationSplitViewColumnWidth(min: Theme.layoutSidebarMin, ideal: Theme.layoutSidebar, max: Theme.layoutSidebarMax)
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
        .paper()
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
        .paper()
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
