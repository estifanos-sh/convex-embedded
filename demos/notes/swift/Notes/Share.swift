import ConvexMobile
import SwiftUI

/// Who a space is shared with (arch/demo-workspace.md §8.2, Share): a name to invite, then each
/// member under their mark with their role. In a private space each member is verified in person,
/// or offers to be: their account is pinned once each person scans the other's code
/// (docs/spec/sync/keys.yaml, Trusted), and the space seals to them from then on.
struct ShareSheet: View {
  let workspace: Workspace
  let space: SpaceModel
  @Environment(\.dismiss) private var dismiss
  @State private var members: Pages<MemberRow>?
  @State private var name = ""
  @State private var verifying = false

  var body: some View {
    let owner = space.role == .owner
    NavigationStack {
      List {
        if owner {
          Section {
            TextField("Invite by name", text: $name)
              .autocorrectionDisabled()
              .submitLabel(.send)
              .onSubmit(invite)
          }
          .paper()
        }
        Section {
          rows
        } header: {
          Header("Members")
        } footer: {
          Footer(
            space.kind == .private
              ? "Editors write pages. Viewers read them. These pages are sealed: they open only on members' own devices, so verify each member in person."
              : "Editors write pages. Viewers read them. New members join as editors.")
        }
        .paper()
        if let failure = workspace.failure {
          Section { FailureRow(message: failure) { workspace.failure = nil } }.paper()
        }
      }
      .grouped()
      .background(Theme.backgroundTertiary)
      .navigationTitle(space.name)
      .navigationBarTitleDisplayMode(.inline)
      .toolbar {
        ToolbarItem(placement: .cancellationAction) { Button("Done") { dismiss() } }
        if owner {
          ToolbarItem(placement: .confirmationAction) {
            Button("Invite", action: invite).disabled(name.trimmingCharacters(in: .whitespaces).isEmpty)
          }
        }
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
          me: member.user == workspace.user,
          verified: !(workspace.keys.value?.unverified.contains(member.user) ?? false)
        ) { verifying = true }
      }
    } else if let failure = members?.failure {
      FailureRow(message: failure) { members?.reopen() }
    } else {
      ProgressView().frame(maxWidth: .infinity)
    }
  }

  private func invite() {
    let invited = name.trimmingCharacters(in: .whitespaces)
    guard !invited.isEmpty else { return }
    name = ""
    Task { await workspace.run("members:create", ["space": space.id, "name": invited, "role": Role.editor.rawValue]) }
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
      PersonMark(user: member.user, name: member.name, size: 28)
      VStack(alignment: .leading, spacing: 2) {
        Text(me ? "You" : member.name).foregroundStyle(Theme.contentPrimary)
        if space.kind == .private, !me {
          if verified {
            Text("Verified in person").font(.subheadline).foregroundStyle(Theme.contentSecondary)
          } else {
            Button("Verify in person", action: verify)
              .font(.subheadline.weight(.medium)).foregroundStyle(Theme.contentPrimary)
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
          Button(me ? "Leave space" : "Remove from space", role: .destructive) {
            Task { await workspace.run("members:remove", ["id": member.id]) }
          }
        } label: {
          HStack(spacing: 3) {
            Text(member.role.label)
            Image(systemName: "chevron.up.chevron.down").font(.caption2.weight(.semibold))
          }
          .foregroundStyle(Theme.contentSecondary)
        }
      } else {
        Text(member.role.label).foregroundStyle(Theme.contentSecondary)
      }
    }
    .padding(.vertical, 2)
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
    VStack(spacing: Theme.spaceXl) {
      Picker("Verify", selection: $segment) {
        Text("My code").tag(0)
        Text("Scan theirs").tag(1)
      }
      .pickerStyle(.segmented)
      if segment == 0 {
        if let keys = workspace.keys.value {
          CodeView(text: keys.fingerprint.filter(\.isNumber))
          Text(Self.digits(keys.fingerprint))
            .font(.body).monospacedDigit().foregroundStyle(Theme.contentSecondary)
            .multilineTextAlignment(.center)
            .textSelection(.enabled)
            .frame(maxWidth: 260)
        } else if let failure = workspace.keys.failure {
          FailureRow(message: failure) { workspace.keys.reopen() }
        } else {
          LoadingState().frame(height: 256)
        }
      } else {
        ScanPane(workspace: workspace)
      }
      Text("Each of you scans the other's code. Sealed pages then go to them alone, never to someone posing as them.")
        .font(.footnote).foregroundStyle(Theme.contentSecondary)
        .frame(maxWidth: .infinity, alignment: .leading)
      Spacer(minLength: 0)
    }
    .padding(Theme.spaceXl)
    .background(Theme.backgroundTertiary)
    .navigationTitle("Verify in person")
    .navigationBarTitleDisplayMode(.inline)
  }

  /// A fingerprint's 40 digits in groups of 5.
  static func digits(_ fingerprint: String) -> String {
    let bare = Array(fingerprint.filter(\.isNumber))
    return stride(from: 0, to: bare.count, by: 5).map { String(bare[$0..<min($0 + 5, bare.count)]) }.joined(separator: " ")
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
            result = await workspace.unlock(text) ?? "Verified. Sealed pages now go to them."
            busy = false
          }
        }
        .frame(height: 280)
        .clipShape(RoundedRectangle(cornerRadius: Theme.cornerGroup, style: .continuous))
      } else {
        Button("Type their code") { workspace.sheet = .scan(.verify) }.buttonStyle(Ink())
      }
      if let result {
        Text(result).font(.footnote).foregroundStyle(Theme.contentPrimary)
      }
    }
  }
}
