import ConvexEmbedded
import SwiftUI

/// Settings: the account, which opens its devices; Trash, sync as words and sign out.
struct SettingsScreen: View {
  let app: AppModel
  let workspace: Workspace

  var body: some View {
    let connection = app.connection
    List {
      Section {
        Button {
          workspace.push(.devices)
        } label: {
          HStack(spacing: Theme.spaceMd) {
            PersonMark(user: workspace.user, name: workspace.name, size: 44)
            VStack(alignment: .leading, spacing: 2) {
              Text(workspace.name).font(.title3.weight(.semibold)).foregroundStyle(Theme.contentPrimary)
              Text(workspace.lock == .locked ? "This \(Device.model) isn't added yet" : "Signed in on this \(Device.model)")
                .font(.subheadline).foregroundStyle(Theme.contentSecondary)
            }
            Spacer()
            Chevron()
          }
          .padding(.vertical, Theme.spaceXs)
          .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .accessibilityHint("Shows this account's devices")
      }
      Section {
        Row(title: "Trash") { workspace.push(.trash) }
      }
      Section {
        LabeledContent("Sync") {
          Text(connection.stance.phase.short)
        }
        if case .stopped(_, .ConvexError(let data)) = connection.stance, let code = EmbeddedErrorCode(data: data) {
          LabeledContent("Stopped by") { Text(code.rawValue).textSelection(.enabled) }
        }
      } footer: {
        if let words = Phase.words(connection, linked: app.links) { Footer(words) }
      }
      Section {
        Button("Sign out") { Task { await app.signOut() } }
          .foregroundStyle(Theme.contentError)
      }
    }
    .grouped()
    .navigationTitle("Settings")
  }
}

/// A row that opens something: its title, a value, the chevron.
struct Row: View {
  let title: String
  var value: String?
  let open: () -> Void

  var body: some View {
    Button(action: open) {
      HStack {
        Text(title).foregroundStyle(Theme.contentPrimary)
        Spacer()
        if let value { Text(value).foregroundStyle(Theme.contentSecondary) }
        Chevron()
      }
      .contentShape(.rect)
    }
    .buttonStyle(.plain)
  }
}

/// This device's keys (arch/demo-workspace.md §8.2, Devices and Locked device, with the tap
/// approval of arch/tap-approval.md): added, the account's devices, each under its mark; not added
/// yet, the request this device shows for one of its account's devices to scan.
struct DevicesScreen: View {
  let app: AppModel
  let workspace: Workspace

  var body: some View {
    Group {
      switch workspace.keys.state {
      case .unloaded: LoadingState()
      case .failed(let failed):
        EmptyState(
          title: "Your devices can't be shown",
          message: failed.code == .unheld
            ? "This \(Device.model) reads its keys once it's online." : failed.message,
          detail: failed.code == .unheld ? nil : failed.detail,
          action: ("Try again", workspace.keys.reopen))
      case .ready(let keys):
        if keys.kind == .locked {
          LockedPanel(workspace: workspace, keys: keys)
        } else {
          DeviceList(app: app, workspace: workspace, keys: keys)
        }
      }
    }
    .background(Theme.backgroundPrimary)
  }
}

/// A device not added yet: its request as a code with its mark in the middle, which another device
/// of the account scans and compares with the mark on its own screen.
private struct LockedPanel: View {
  let workspace: Workspace
  let keys: KeysState

  var body: some View {
    ScrollView {
      VStack(alignment: .leading, spacing: Theme.spaceXxl) {
        if let request = keys.request {
          Text("Scan this with a phone or Mac that already opens your sealed spaces.")
            .font(.subheadline).foregroundStyle(Theme.contentSecondary)
          CodeView(text: request, mark: request)
            .frame(maxWidth: .infinity)
            .padding(.top, Theme.spaceXl)
          Text("The other screen shows this same mark. If they match, it's this \(Device.model).")
            .font(.subheadline).foregroundStyle(Theme.contentSecondary)
            .multilineTextAlignment(.center)
            .frame(maxWidth: .infinity)
        } else {
          Text("Shared spaces open here. Making a space, and private ones, wait until a device that already opens your sealed spaces adds this one.")
            .font(.subheadline).foregroundStyle(Theme.contentSecondary)
          Button("Scan a code") { workspace.sheet = .scan(.unlock) }.buttonStyle(Ink())
        }
      }
      .padding(.horizontal, Theme.spaceXl)
      .frame(maxWidth: 480, alignment: .leading)
      .frame(maxWidth: .infinity)
    }
    .safeAreaInset(edge: .bottom) {
      VStack(spacing: Theme.spaceXs) {
        // The code this device's synced slot holds for its account (docs/spec/sync/keys.yaml, Recovery).
        if let saved = keys.recovery {
          Button("Use saved recovery code") {
            Task { if let failed = await workspace.unlocking(saved) { workspace.failure = failed } }
          }
          .buttonStyle(Quiet())
        }
        Button("Use a recovery code") { workspace.sheet = .scan(.unlock) }
          .buttonStyle(Quiet())
      }
      .padding(.bottom, Theme.spaceSm)
    }
    .navigationTitle("Add this \(Device.model)")
  }
}

/// The account's devices, this one first, each under its mark; then adding one and the recovery code.
private struct DeviceList: View {
  let app: AppModel
  let workspace: Workspace
  let keys: KeysState
  @State private var removing: DeviceRow?

  var body: some View {
    List {
      Section {
        switch workspace.devices.state {
        case .unloaded: ProgressView().frame(maxWidth: .infinity)
        case .failed(let failed): FailureRow(failure: failed) { workspace.devices.reopen() }
        case .ready(let devices):
          ForEach(Self.ordered(devices)) { device in
            HStack(spacing: Theme.spaceMd) {
              DeviceMark(key: device.device, size: 32)
              VStack(alignment: .leading, spacing: 2) {
                Text(device.current ? "This \(Device.model)" : device.name.isEmpty ? "Unnamed device" : device.name)
                  .foregroundStyle(Theme.contentPrimary)
                if device.current {
                  Text(status).font(.subheadline).foregroundStyle(Theme.contentSecondary)
                }
              }
            }
            .padding(.vertical, 2)
            .swipeActions {
              if !device.current {
                Button("Remove", systemImage: Icon.trash.symbol) { removing = device }.labelStyle(.iconOnly).tint(.red)
              }
            }
          }
        }
      }
      Section {
        Row(title: "Add a device") { workspace.sheet = .scan(.add) }
        if let link = keys.link {
          NavigationLink("Show a code to scan") { LinkScreen(name: workspace.name, link: link) }
        }
        if let recovery = keys.recovery {
          NavigationLink("Recovery code") { RecoveryScreen(workspace: workspace, code: recovery) }
        }
      } footer: {
        Footer("A device can open your sealed spaces only after one of these adds it.")
      }
    }
    .grouped()
    .navigationTitle("Devices")
    .navigationSubtitle(Phase.words(app.connection, linked: app.links) ?? "")
    .confirmationDialog(
      "Remove \(removing?.name ?? "this device")?",
      isPresented: Binding(get: { removing != nil }, set: { if !$0 { removing = nil } }),
      titleVisibility: .visible
    ) {
      Button("Remove", role: .destructive) {
        if let device = removing { Task { await workspace.remove(device: device.device) } }
      }
    } message: {
      Text("It can no longer open your sealed spaces. Your other devices move to new keys.")
    }
  }

  /// What this device is doing now, in words.
  private var status: String {
    let unsent = app.connection.stance.unsent
    if unsent > 0 { return unsent == 1 ? "1 edit waiting to send" : "\(unsent) edits waiting to send" }
    return app.connection.stance == .synced ? "Up to date" : "Your edits are saved here"
  }

  /// This device first, then by name.
  static func ordered(_ devices: [DeviceRow]) -> [DeviceRow] {
    devices.sorted { a, b in a.current == b.current ? a.name < b.name : a.current }
  }
}

/// The account's link as a code a new device with a camera scans, its text under it.
private struct LinkScreen: View {
  let name: String
  let link: String

  var body: some View {
    VStack(spacing: Theme.spaceXl) {
      Text("On the new device, sign in as \(name) and choose Use a recovery code. Then scan this code, or type it.")
        .font(.subheadline).foregroundStyle(Theme.contentSecondary)
        .frame(maxWidth: .infinity, alignment: .leading)
      LinkCode(link: link)
      Spacer()
    }
    .padding(.horizontal, Theme.spaceXl)
    .background(Theme.backgroundPrimary)
    .navigationTitle("Show a code")
    .navigationBarTitleDisplayMode(.inline)
  }
}

/// The account's link code, its text under it for a device that types it.
struct LinkCode: View {
  let link: String
  /// The text last put on the pasteboard, so a new link reads uncopied.
  @State private var copied: String?

  var body: some View {
    VStack(spacing: Theme.spaceMd) {
      CodeView(text: link.replacingOccurrences(of: "-", with: ""))
      Text(link)
        .font(.body).monospacedDigit().foregroundStyle(Theme.contentPrimary)
        .multilineTextAlignment(.center)
        .textSelection(.enabled)
      Button(copied == link ? "Copied" : "Copy the code") {
        UIPasteboard.general.string = link
        copied = link
      }
      .buttonStyle(Quiet())
    }
    .frame(maxWidth: .infinity)
  }
}

/// The recovery code, shown until it is typed back, which confirms it was written down.
private struct RecoveryScreen: View {
  let workspace: Workspace
  let code: String
  @State private var step = Step.code
  @State private var typed = ""

  /// The code shown, then typed back, then refused with why until the next check.
  private enum Step {
    case code, check, refused(Failure)
  }

  private var confirming: Bool {
    if case .code = step { false } else { true }
  }

  var body: some View {
    List {
      Section {
        if confirming {
          TextField("Type your recovery code", text: $typed)
            .textInputAutocapitalization(.characters)
            .autocorrectionDisabled()
        } else {
          Text(code)
            .font(.title3.weight(.semibold)).tracking(1)
            .foregroundStyle(Theme.contentPrimary)
            .textSelection(.enabled)
            .padding(.vertical, Theme.spaceSm)
        }
      } footer: {
        Footer(
          confirming
            ? "Type it as you wrote it. Once it matches, it's no longer shown here."
            : "If you lose every device, this code opens your sealed spaces again. Write it down somewhere safe.")
      }
      if case .refused(let failure) = step {
        Section { FailureRow(failure: failure) { step = .check } }
      }
      Section {
        if confirming {
          Button("Check") {
            Task { step = await workspace.unlocking(typed).map(Step.refused) ?? .check }
          }
            .buttonStyle(Ink())
            .disabled(typed.trimmingCharacters(in: .whitespaces).isEmpty)
        } else {
          Button("I wrote it down") { step = .check }.buttonStyle(Ink())
        }
      }
      .listRowInsets(EdgeInsets())
      .listRowBackground(Color.clear)
    }
    .grouped()
    .navigationTitle("Recovery code")
  }
}
