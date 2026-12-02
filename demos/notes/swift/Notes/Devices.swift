import ConvexMobile
import SwiftUI

/// Settings: the account, this device's keys and devices.
struct SettingsScreen: View {
  let app: AppModel
  let workspace: Workspace

  var body: some View {
    List {
      Section {
        HStack(spacing: Theme.spaceMd) {
          Avatar(name: workspace.name, size: 40)
          VStack(alignment: .leading, spacing: 2) {
            Text(workspace.name).font(.figtree(Theme.sizeHeadline, .semibold))
            Text("Signed in on this device").font(.figtree(Theme.sizeFootnote)).foregroundStyle(Theme.contentSecondary)
          }
        }
        .padding(.vertical, Theme.spaceXs)
      }
      Section {
        Button {
          workspace.push(.devices)
        } label: {
          HStack {
            Label("Devices", systemImage: Icon.devices.symbol).foregroundStyle(Theme.contentPrimary)
            Spacer()
            if workspace.lock == .locked {
              Text("Locked").font(.figtree(Theme.sizeFootnote)).foregroundStyle(Theme.statusSealed)
            }
            Image(.disclosure).font(.system(size: 12, weight: .semibold)).foregroundStyle(Theme.contentTertiary)
          }
        }
      } footer: {
        Text("Your devices hold the keys to your private spaces. Add a device to read them there too.")
      }
      Section {
        Button("Sign out", role: .destructive) { Task { await app.signOut() } }
      }
    }
    .font(.figtree(Theme.sizeLabel))
    .scrollContentBackground(.hidden)
    .background(Theme.backgroundPrimary)
    .navigationTitle("Settings")
  }
}

/// This device's keys (arch/demo-workspace.md §8.2, Devices and Locked device, with the tap
/// approval of arch/tap-approval.md): unlocked, the account's devices, Add a device, which scans
/// the new device's request, and the recovery code until it is typed back; locked, the request
/// this device shows for one of its account's devices to scan, and the link or recovery code it
/// can scan or type instead.
struct DevicesScreen: View {
  let workspace: Workspace

  var body: some View {
    Group {
      switch workspace.keys.state {
      case .loading: LoadingState()
      case .failed(let failed):
        EmptyState(
          icon: .devices, title: "Keys unavailable",
          message: failed.code == .pending ? "This device reads its keys once it reaches the deployment." : failed.message,
          action: ("Try again", workspace.keys.reopen))
      case .ready(let keys):
        if keys.kind == .locked {
          LockedPanel(workspace: workspace, keys: keys)
        } else {
          UnlockedList(workspace: workspace, keys: keys)
        }
      }
    }
    .background(Theme.backgroundPrimary)
    .navigationTitle("Devices")
  }
}

/// A locked device, full canvas: its request as a large code another device of the account scans,
/// or, while the core shows none, the way to scan or type a code from another device.
private struct LockedPanel: View {
  let workspace: Workspace
  let keys: KeysState

  var body: some View {
    ScrollView {
      VStack(spacing: Theme.spaceLg) {
        if let request = keys.request {
          Text("Add this device from your other phone")
            .font(.figtree(Theme.sizeTitle, .semibold)).foregroundStyle(Theme.contentPrimary)
            .multilineTextAlignment(.center)
          GeometryReader { frame in
            CodeView(text: request, side: min(frame.size.width * 0.7, 360))
              .frame(maxWidth: .infinity)
          }
          .aspectRatio(1, contentMode: .fit)
          .frame(maxWidth: 420)
          Text("On a device you are already signed in on, open Settings, then Devices, then Add a device, and point it here.")
            .font(.figtree(Theme.sizeBody)).foregroundStyle(Theme.contentSecondary)
            .multilineTextAlignment(.center)
          Button("Scan a code instead", systemImage: Icon.scanCode.symbol) { workspace.sheet = .scan(.unlock) }
            .font(.figtree(Theme.sizeLabel, .medium))
        } else {
          Image(.sealed)
            .font(.system(size: 48))
            .foregroundStyle(Theme.statusSealed)
            .padding(.top, Theme.spaceXxxl)
          Text("This device is locked")
            .font(.figtree(Theme.sizeTitle, .semibold)).foregroundStyle(Theme.contentPrimary)
          Text("Shared spaces work as usual. To read your private spaces here, add this device from one you are already signed in on.")
            .font(.figtree(Theme.sizeBody)).foregroundStyle(Theme.contentSecondary)
            .multilineTextAlignment(.center)
          Button {
            workspace.sheet = .scan(.unlock)
          } label: {
            Label("Scan code", systemImage: Icon.scanCode.symbol)
              .font(.figtree(Theme.sizeLabel, .semibold))
              .frame(maxWidth: 280, minHeight: 44)
          }
          .buttonStyle(.borderedProminent)
          Button {
            workspace.sheet = .scan(.unlock)
          } label: {
            Text("Type code").font(.figtree(Theme.sizeLabel, .medium)).frame(maxWidth: 280, minHeight: 44)
          }
          .buttonStyle(.bordered)
        }
        Text("Lost every device? Use your recovery code.")
          .font(.figtree(Theme.sizeFootnote)).foregroundStyle(Theme.contentTertiary)
          .padding(.top, Theme.spaceSm)
      }
      .frame(maxWidth: 480)
      .padding(Theme.spaceXxl)
      .frame(maxWidth: .infinity)
    }
  }
}

private struct UnlockedList: View {
  let workspace: Workspace
  let keys: KeysState
  @State private var removing: DeviceRow?

  var body: some View {
    List {
      Section {
        switch workspace.devices.state {
        case .loading: ProgressView().frame(maxWidth: .infinity)
        case .failed(let failed): Text(failed.message).foregroundStyle(Theme.contentError)
        case .ready(let devices):
          ForEach(Self.ordered(devices)) { device in
            HStack(spacing: Theme.spaceMd) {
              Image(systemName: Self.glyph(device.name))
                .font(.system(size: Theme.iconLg)).foregroundStyle(Theme.contentSecondary)
                .frame(width: Theme.iconXl)
              VStack(alignment: .leading, spacing: 2) {
                Text(device.name.isEmpty ? "Unnamed device" : device.name)
                  .font(.figtree(Theme.sizeLabel, .medium))
                if device.current {
                  Text("This device").font(.figtree(Theme.sizeCaption, .medium)).foregroundStyle(Theme.contentAccent)
                }
              }
              Spacer()
              if !device.current {
                Menu {
                  Button("Remove", systemImage: Icon.trash.symbol, role: .destructive) { removing = device }
                } label: {
                  Image(.more).foregroundStyle(Theme.contentTertiary).frame(width: 32, height: 32)
                }
              }
            }
            .frame(minHeight: Theme.layoutTouchIos)
          }
        }
        Button {
          workspace.sheet = .scan(.add)
        } label: {
          Label("Add a device", systemImage: Icon.scanCode.symbol).font(.figtree(Theme.sizeLabel, .semibold))
        }
      } header: {
        SectionTitle("Your devices")
      } footer: {
        Text("Add a device by scanning the code it shows once you sign in there.")
      }
      if let link = keys.link {
        Section {
          NavigationLink {
            LinkCard(link: link)
          } label: {
            Label("Show a code for your new device", systemImage: Icon.showCode.symbol)
          }
        } footer: {
          Text("For a new device with a camera, such as a phone joining from this laptop.")
        }
      }
      if let recovery = keys.recovery {
        RecoverySection(workspace: workspace, code: recovery)
      }
      Section {
        NavigationLink {
          VerifyCard(workspace: workspace)
        } label: {
          Label("Your verification code", systemImage: Icon.verified.symbol)
        }
      }
    }
    .font(.figtree(Theme.sizeLabel))
    .scrollContentBackground(.hidden)
    .confirmationDialog(
      "Remove \(removing?.name ?? "this device")?", isPresented: Binding(get: { removing != nil }, set: { if !$0 { removing = nil } }),
      titleVisibility: .visible
    ) {
      Button("Remove", role: .destructive) {
        if let device = removing { Task { await workspace.remove(device: device.device) } }
      }
    } message: {
      Text("It can no longer read your private spaces. Your other devices move to fresh keys.")
    }
  }

  /// This device first, then by name.
  static func ordered(_ devices: [DeviceRow]) -> [DeviceRow] {
    devices.sorted { a, b in a.current == b.current ? a.name < b.name : a.current }
  }

  static func glyph(_ name: String) -> String {
    let lower = name.lowercased()
    if lower.contains("ipad") { return "ipad" }
    if lower.contains("iphone") { return "iphone" }
    if lower.contains("mac") || lower.contains("laptop") { return "laptopcomputer" }
    if lower.contains("android") || lower.contains("pixel") || lower.contains("phone") { return "smartphone" }
    if lower.contains("chrome") || lower.contains("safari") || lower.contains("firefox") || lower.contains("browser") {
      return "globe"
    }
    return "desktopcomputer"
  }
}

/// The account's link code as a code a new device scans, its text in four groups under it.
private struct LinkCard: View {
  let link: String
  @State private var copied = false

  var body: some View {
    VStack(spacing: Theme.spaceLg) {
      CodeView(text: link.replacingOccurrences(of: "-", with: ""))
        .transition(.scale(scale: 0.9).combined(with: .opacity))
      CodeText(text: link)
      Button(copied ? "Copied" : "Copy", systemImage: copied ? "checkmark" : "doc.on.doc") {
        UIPasteboard.general.string = link
        copied = true
      }
      .font(.figtree(Theme.sizeLabel, .medium))
      Text("On your new device, sign in and scan this.")
        .font(.figtree(Theme.sizeBody)).foregroundStyle(Theme.contentSecondary)
      Spacer()
    }
    .padding(Theme.spaceXl)
    .frame(maxWidth: .infinity)
    .background(Theme.backgroundPrimary)
    .navigationTitle("Add a device")
    .navigationBarTitleDisplayMode(.inline)
  }
}

/// The recovery code, shown until it is typed back, which confirms it was written down.
private struct RecoverySection: View {
  let workspace: Workspace
  let code: String
  @State private var confirming = false
  @State private var typed = ""
  @State private var failure: String?

  var body: some View {
    Section {
      if confirming {
        TextField("Type your recovery code", text: $typed)
          .font(.system(size: Theme.sizeText, design: .monospaced))
          .textInputAutocapitalization(.characters)
          .autocorrectionDisabled()
        Button("Confirm") {
          Task { failure = await workspace.unlock(typed) }
        }
        .disabled(typed.trimmingCharacters(in: .whitespaces).isEmpty)
        if let failure { Text(failure).font(.figtree(Theme.sizeFootnote)).foregroundStyle(Theme.contentError) }
      } else {
        CodeText(text: code).frame(maxWidth: .infinity).padding(.vertical, Theme.spaceSm)
        Button("I wrote it down") { confirming = true }
      }
    } header: {
      SectionTitle("Recovery code")
    } footer: {
      Text("If you lose every device, this code restores your private spaces. It is shown until you type it back.")
    }
  }
}
