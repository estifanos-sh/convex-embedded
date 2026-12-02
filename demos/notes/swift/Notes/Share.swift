import ConvexMobile
import SwiftUI

/// Who a space is shared with (arch/demo-workspace.md §8.2, Share): an invite by name with a role,
/// then each member with their role. In a private space each member is Verified, or carries a
/// Verify button: their account is pinned once each person scans the other's code in person
/// (docs/spec/sync/keys.yaml, Trusted), and the space seals to them from then on.
struct ShareSheet: View {
  let workspace: Workspace
  let space: SpaceModel
  @Environment(\.dismiss) private var dismiss
  @State private var members: Pages<MemberRow>?
  @State private var name = ""
  @State private var role = Role.editor
  @State private var verifying = false

  var body: some View {
    NavigationStack {
      List {
        if space.role == .owner {
          Section {
            HStack(spacing: Theme.spaceSm) {
              TextField("Invite by name", text: $name)
                .font(.figtree(Theme.sizeBody))
                .autocorrectionDisabled()
                .submitLabel(.send)
                .onSubmit(invite)
              Menu {
                Picker("Role", selection: $role) {
                  ForEach([Role.editor, .viewer, .owner]) { Text($0.label).tag($0) }
                }
              } label: {
                HStack(spacing: 2) {
                  Text(role.label)
                  Image(systemName: "chevron.up.chevron.down").font(.system(size: 9, weight: .semibold))
                }
                .font(.figtree(Theme.sizeFootnote, .medium))
              }
              Button("Invite", action: invite)
                .font(.figtree(Theme.sizeLabel, .semibold))
                .disabled(name.trimmingCharacters(in: .whitespaces).isEmpty)
            }
          }
          .listRowBackground(Theme.backgroundSecondary)
        }
        Section {
          rows
        } footer: {
          if space.kind == .private {
            Text("This space is end-to-end encrypted. Only its members' devices can read it; verify each member in person.")
              .font(.figtree(Theme.sizeFootnote))
          }
        }
        .listRowBackground(Theme.backgroundSecondary)
        if let failure = workspace.failure {
          ErrorBanner(message: failure) { workspace.failure = nil }.listRowBackground(Color.clear)
        }
      }
      .scrollContentBackground(.hidden)
      .background(Theme.backgroundPrimary)
      .navigationTitle("Share")
      .navigationBarTitleDisplayMode(.inline)
      .toolbar {
        ToolbarItem(placement: .principal) {
          HStack(spacing: Theme.spaceXs) {
            if space.kind == .private { Image(.locked).foregroundStyle(Theme.statusSealed) }
            Text("Share \(space.name)").font(.figtree(Theme.sizeHeadline, .semibold))
          }
        }
        ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } }
      }
      .navigationDestination(isPresented: $verifying) { VerifyCard(workspace: workspace) }
    }
    .presentationDetents([.medium, .large])
    .presentationDragIndicator(.visible)
    .onAppear {
      if members == nil {
        members = Pages(workspace.client, "members:list", ["space": space.id], numItems: 64)
      }
    }
    .onDisappear { members?.close() }
  }

  @ViewBuilder private var rows: some View {
    if let members, members.status != .loadingFirstPage {
      ForEach(members.results) { member in
        MemberLine(
          workspace: workspace, space: space, member: member,
          me: member.user == Self.principal(workspace.name),
          verified: !(workspace.keys.value?.unverified.contains(member.user) ?? false)
        ) { verifying = true }
      }
    } else if let failure = members?.failure {
      Text(failure).font(.figtree(Theme.sizeFootnote)).foregroundStyle(Theme.contentError)
    } else {
      ProgressView().frame(maxWidth: .infinity)
    }
  }

  private func invite() {
    let invited = name.trimmingCharacters(in: .whitespaces)
    guard !invited.isEmpty else { return }
    name = ""
    Task { await workspace.run("members:create", ["space": space.id, "name": invited, "role": role.rawValue]) }
  }

  /// The principal the demo's sign-in names for `name`, as `convex/lib/access.ts` derives it.
  static func principal(_ name: String) -> String {
    "\(SignIn.issuer)|\(name.trimmingCharacters(in: .whitespaces).lowercased())"
  }
}

private struct MemberLine: View {
  let workspace: Workspace
  let space: SpaceModel
  let member: MemberRow
  let me: Bool
  let verified: Bool
  let verify: () -> Void

  var body: some View {
    HStack(spacing: Theme.spaceMd) {
      Avatar(name: member.name)
      VStack(alignment: .leading, spacing: 2) {
        HStack(spacing: Theme.spaceXs) {
          Text(member.name).font(.figtree(Theme.sizeLabel, .medium)).foregroundStyle(Theme.contentPrimary)
          if me {
            Text("you").font(.figtree(Theme.sizeCaption, .medium)).foregroundStyle(Theme.contentTertiary)
          }
        }
        if space.kind == .private, !me {
          if verified {
            Label("Verified", systemImage: Icon.verified.symbol)
              .font(.figtree(Theme.sizeCaption, .medium)).foregroundStyle(Theme.statusSynced)
          } else {
            Button("Verify", systemImage: Icon.showCode.symbol, action: verify)
              .font(.figtree(Theme.sizeCaption, .semibold))
              .buttonStyle(.borderless)
          }
        }
      }
      Spacer(minLength: 0)
      if space.role == .owner {
        Menu {
          Picker("Role", selection: Binding(get: { member.role }, set: { set($0) })) {
            ForEach(Role.allCases) { Text($0.label).tag($0) }
          }
          Divider()
          Button(me ? "Leave space" : "Remove", role: .destructive) {
            Task { await workspace.run("members:remove", ["id": member.id]) }
          }
        } label: {
          roleLabel
        }
      } else {
        roleLabel
      }
    }
    .frame(minHeight: Theme.layoutTouchIos)
  }

  private var roleLabel: some View {
    Text(member.role.label).font(.figtree(Theme.sizeFootnote)).foregroundStyle(Theme.contentSecondary)
  }

  private func set(_ role: Role) {
    guard role != member.role else { return }
    Task { await workspace.run("members:update", ["id": member.id, "role": role.rawValue]) }
  }
}

/// Two people verify each other in person: each shows their account's fingerprint as a code, and
/// each scans the other's, which pins that account (docs/spec/sync/keys.yaml, Texts, Trusted).
struct VerifyCard: View {
  let workspace: Workspace
  @State private var segment = 0

  var body: some View {
    VStack(spacing: Theme.spaceLg) {
      Picker("Verify", selection: $segment) {
        Text("My code").tag(0)
        Text("Scan").tag(1)
      }
      .pickerStyle(.segmented)
      if segment == 0 {
        if let keys = workspace.keys.value {
          CodeView(text: keys.fingerprint.filter(\.isNumber))
            .transition(.scale(scale: 0.9).combined(with: .opacity))
          CodeText(text: CodeText.digits(keys.fingerprint))
            .frame(maxWidth: 260)
        } else if let failure = workspace.keys.failure {
          ErrorBanner(message: failure) { workspace.keys.reopen() }
        } else {
          LoadingState().frame(height: 256)
        }
      } else {
        ScanPane(workspace: workspace)
      }
      Text("Each of you scans the other's code. The space then seals to them alone, never to an account posing as them.")
        .font(.figtree(Theme.sizeFootnote)).foregroundStyle(Theme.contentTertiary)
        .multilineTextAlignment(.center)
      Spacer(minLength: 0)
    }
    .padding(Theme.spaceXl)
    .background(Theme.backgroundPrimary)
    .navigationTitle("Verify")
    .navigationBarTitleDisplayMode(.inline)
    .animation(.easeOut(duration: Theme.motionStandard), value: segment)
  }
}

/// The camera inline, reading a person's fingerprint into `keys.unlock`.
private struct ScanPane: View {
  let workspace: Workspace
  @State private var result: String?
  @State private var busy = false

  var body: some View {
    VStack(spacing: Theme.spaceMd) {
      if Scanner.available {
        Scanner { text in
          guard !busy else { return }
          busy = true
          Task {
            result = await workspace.unlock(text) ?? "Verified"
            busy = false
          }
        }
        .frame(height: 280)
        .clipShape(RoundedRectangle(cornerRadius: Theme.radiusMedium, style: .continuous))
      } else {
        Button("Type their code", systemImage: Icon.scanCode.symbol) { workspace.sheet = .scan(.verify) }
          .frame(height: 280)
      }
      if let result {
        Text(result).font(.figtree(Theme.sizeFootnote, .medium))
          .foregroundStyle(result == "Verified" ? Theme.statusSynced : Theme.contentError)
      }
    }
  }
}
