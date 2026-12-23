import ConvexEmbedded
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
      } else if waiting {
        LoadingState()
      } else {
        SignInScreen(app: app).transition(.opacity)
      }
    }
    .animation(.easeOut(duration: Theme.motionStandard), value: app.workspace == nil)
  }

  /// Restoring this device's session, or signing out: no form to act on yet.
  private var waiting: Bool {
    switch app.auth {
    case .restore, .exit: true
    case .signedOut, .signingIn, .newAccount, .signedIn: false
    }
  }
}

/// Sign-in with a passkey (`convex/auth.ts`): one button whose system sheet offers every passkey
/// for the deployment's `RP_ID`, the chosen one naming the account; Create account asks a name for
/// a new account's passkey. The form beside the mosaic on a screen wider than tall, under it on a
/// phone, low within a thumb's reach.
private struct SignInScreen: View {
  let app: AppModel
  @State private var name = ""
  /// Whether the form shows Create account's name field rather than the passkey sign-in.
  @State private var creating = false
  /// Whether the screen, keyboard or not, is wide enough to set the form beside the mosaic.
  @State private var beside = false
  @FocusState private var focused: Bool
  @Environment(\.horizontalSizeClass) private var size

  private var busy: Bool {
    switch app.auth {
    case .signingIn, .newAccount: true
    case .restore, .signedOut, .signedIn, .exit: false
    }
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
  }

  private var form: some View {
    let blank = name.trimmingCharacters(in: .whitespaces).isEmpty
    let failure = app.signInFailure
    return VStack(spacing: Theme.spaceLg) {
      if creating {
        TextField("Username", text: $name)
          .textInputAutocapitalization(.never)
          .autocorrectionDisabled()
          .submitLabel(.go)
          .focused($focused)
          .onSubmit(create)
          .disabled(busy)
          .padding(.horizontal, Theme.spaceLg)
          .frame(height: 50)
          .background(Theme.backgroundSecondary, in: .rect(cornerRadius: 12, style: .continuous))
          .overlay {
            RoundedRectangle(cornerRadius: 12, style: .continuous)
              .strokeBorder(failure == nil ? Theme.lineStandard : Theme.contentError)
          }
      }
      if let failure {
        VStack(alignment: .leading, spacing: Theme.spaceSm) {
          Text(failure)
            .font(.footnote)
            .foregroundStyle(Theme.contentError)
          if let detail = app.signInDetail { Details(code: detail) }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, Theme.spaceXs)
      }
      Button(action: creating ? create : signIn) {
        // The label keeps its place while busy, so the button never changes size.
        Text(creating ? "Create account" : "Sign in with passkey")
          .opacity(busy ? 0 : 1)
          .overlay {
            if busy { ProgressView().tint(Theme.brandContent) }
          }
          .frame(maxWidth: .infinity)
          .accessibilityValue(busy ? "Waiting for your passkey" : "")
      }
      .buttonStyle(.borderedProminent)
      .buttonBorderShape(.capsule)
      .controlSize(.large)
      .tint(Theme.brandBase)
      .disabled(creating && blank)
      .allowsHitTesting(!busy)
      Button(creating ? "I have a passkey" : "Create account") {
        creating.toggle()
        focused = creating
      }
      .font(.subheadline.weight(.semibold))
      .tint(Theme.accentBase)
      .disabled(busy)
    }
  }

  private func signIn() {
    guard !busy else { return }
    Task { await app.signIn() }
  }

  private func create() {
    guard !busy, !name.trimmingCharacters(in: .whitespaces).isEmpty else { return }
    Task { await app.create(name) }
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
    case .page(let id, let space)?:
      if let page = workspace.page(id, in: space) {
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

/// A new space: its name, and who can read it. Every space, shared or sealed, names its keyring,
/// which only a device holding its account's key roots (docs/spec/sync/keys.yaml, Rooted;
/// docs/spec/fields/sealed.yaml, Call), so a device not added yet is offered the way in instead:
/// what the sheet shows is derived from the keys' state, never stored beside it.
private struct NewSpaceSheet: View {
  let workspace: Workspace
  @Environment(\.dismiss) private var dismiss
  @State private var title = ""
  @State private var kind = SpaceKind.shared
  /// The create with the client, until it answers.
  @State private var creating: Task<Void, Never>?

  var body: some View {
    NavigationStack {
      Group {
        switch workspace.keys.state {
        case .unloaded: LoadingState()
        case .failed(let failed):
          EmptyState(
            title: "A space can't be made yet",
            message: failed.code == .unheld
              ? "This \(Device.model) reads its keys once it's online." : failed.message,
            detail: failed.code == .unheld ? nil : failed.detail,
            action: ("Try again", workspace.keys.reopen))
        case .ready(let keys) where keys.kind == .locked:
          List {
            Section {
              Button("Add this \(Device.model)") {
                dismiss()
                workspace.show(.devices)
              }
            } footer: {
              Footer("Add this \(Device.model) from a device that already opens your sealed spaces to make a space here.")
            }
          }
          .grouped()
        case .ready:
          form
        }
      }
      .navigationTitle("New space")
      .navigationBarTitleDisplayMode(.inline)
      .toolbar {
        ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
        if workspace.lock == .unlocked {
          ToolbarItem(placement: .confirmationAction) {
            Button("Create") {
              creating = Task {
                if let space = await workspace.create(kind, title: title.trimmingCharacters(in: .whitespaces)) {
                  dismiss()
                  workspace.show(.space(space))
                }
                creating = nil
              }
            }
            .disabled(title.trimmingCharacters(in: .whitespaces).isEmpty || creating != nil)
          }
        }
      }
    }
    .presentationDetents([.medium])
  }

  private var form: some View {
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
  }
}
