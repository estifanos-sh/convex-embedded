import ConvexEmbedded
import SwiftUI

/// Who a space is shared with (arch/demo-workspace.md §8.2, Share): each member under their mark
/// with their role, and for an owner an invite link. A link goes out through the library's share
/// sheet, its text in the fragment no server receives, and whoever opens it first joins in the
/// role it names (docs/spec/sync/keys.yaml, Invited). In a private space each member is verified
/// in person, or offers to be: their account is pinned once each person scans the other's code
/// (Trusted), and the space seals to them from then on.
struct ShareSheet: View {
  let workspace: Workspace
  let space: SpaceModel
  @Environment(\.dismiss) private var dismiss
  @State private var members: Pages<MemberRow>?
  @State private var links: Pages<InviteRow>?
  /// A role change or removal the deployment refused, kept on this device as a `rejected` revision
  /// of the member's row and never through its call (docs/spec/mutations/revisions.yaml, Origin).
  @State private var refused: Live<RefusedMember?>?
  @State private var shown = Shown.sheet

  /// What the sheet presents over itself: nothing, the in-person verify card, or the ask to end
  /// the space.
  private enum Shown {
    case sheet, verify, end(SpaceModel)
  }

  private var verifying: Binding<Bool> {
    Binding(
      get: { if case .verify = shown { true } else { false } },
      set: { presented in
        if presented { shown = .verify } else if case .verify = shown { shown = .sheet }
      })
  }

  private var ending: Binding<SpaceModel?> {
    Binding(
      get: { if case .end(let space) = shown { space } else { nil } },
      set: { asked in
        if let asked { shown = .end(asked) } else if case .end = shown { shown = .sheet }
      })
  }

  var body: some View {
    NavigationStack {
      List {
        Section {
          rows
          // Whoever has not verified this account needs its code, however this device reads theirs.
          if space.kind == .private {
            Button("Check codes in person") { shown = .verify }
          }
        } header: {
          Header("Members")
        } footer: {
          if space.kind == .private {
            Footer("These pages are sealed: they open only on members' own devices, so verify each member in person.")
          }
        }
        if let kept = refused?.value.flatMap({ $0 }) {
          Section {
            Notice(
              title: "Your change wasn't saved", detail: kept.revision.why, unread: true,
              code: kept.revision.unexplained)
            Button("OK") {
              Task {
                await workspace.run("members:dismiss", ["id": kept.member, "revId": kept.revision.revId])
              }
            }
          }
        } else if let failure = refused?.failed {
          Section { FailureRow(failure: failure) { refused?.reopen() } }
        }
        if let failure = workspace.failure {
          Section { FailureRow(failure: failure) { workspace.failure = nil } }
        }
        if space.role == .owner, space.writable {
          Links(workspace: workspace, space: space, open: links)
        }
        Section {
          Button(space.ending, role: .destructive) { shown = .end(space) }
            .foregroundStyle(Theme.contentError)
        }
      }
      .grouped()
      .endingSpace(workspace, asking: ending)
      .background(Theme.backgroundTertiary)
      .navigationTitle(space.name)
      .navigationBarTitleDisplayMode(.inline)
      .toolbar {
        ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } }
      }
      .navigationDestination(isPresented: verifying) { VerifyCard(workspace: workspace) }
    }
    .presentationDetents([.large])
    .presentationDragIndicator(.visible)
    .onAppear {
      if members == nil {
        members = Pages(workspace.client, "members:list", ["space": space.id], numItems: Lists.page)
      }
      if refused == nil {
        refused = Live(workspace.client, "members:refused", ["space": space.id])
      }
      if links == nil, space.role == .owner, space.writable {
        links = Pages(workspace.client, "invites:list", ["space": space.id], numItems: Lists.page)
      }
    }
    .onDisappear {
      members?.close()
      refused?.close()
      links?.close()
    }
  }

  @ViewBuilder private var rows: some View {
    if let members, members.status != .loadingFirstPage {
      let listed = members.results
      // Another owner may be among the members not loaded yet; `members:remove` refuses the last
      // owner's leaving either way.
      let alone = members.status == .exhausted && listed.filter { $0.role == .owner }.count < 2
      ForEach(listed) { member in
        MemberLine(
          workspace: workspace, space: space, member: member,
          me: member.user == workspace.user, alone: alone,
          unverified: workspace.keys.value?.unverified.first(where: { $0.user == member.user })?.kind
        ) { shown = .verify }
      }
      Further(members)
    } else if let failure = members?.failed {
      FailureRow(failure: failure) { members?.reopen() }
    } else {
      ProgressView().frame(maxWidth: .infinity)
    }
  }
}

/// The invite section's last mint: none, one asked and not yet answered, its link shown as a code
/// to scan, or the refusal it met.
private enum Minted: Equatable {
  case none
  case asked
  case shown(link: String, role: Role)
  case failed(Failure)
}

/// The invite section: the role a link joins as, one button that hands a fresh link to the
/// library's share sheet and then shows it as a code to scan, and the links nobody has joined by
/// yet, each of which turns off. The app's row of a link is keyed by the token `keys.invite`
/// answers, which the joiner's `keys.unlock` of the link answers too, so the app draws no code of
/// its own; the code shown is the link `keys.invite` answers beside it.
private struct Links: View {
  let workspace: Workspace
  let space: SpaceModel
  let open: Pages<InviteRow>?
  @State private var role = Role.editor
  @State private var minted = Minted.none

  var body: some View {
    // A locked device mints no invite (docs/spec/sync/keys.yaml, Invited); it still turns one off.
    if space.editable {
      Section {
        Picker("Anyone with the link joins as", selection: $role) {
          Text(Role.editor.label).tag(Role.editor)
          Text(Role.viewer.label).tag(Role.viewer)
        }
        .pickerStyle(.menu)
        .foregroundStyle(Theme.contentPrimary)
        if case .failed(let failure) = minted {
          FailureRow(failure: failure) { minted = .none }
        }
      } header: {
        Header("Invite with a link")
      } footer: {
        Footer("Editors write pages. Viewers read them.")
      }
      Section {
        Button(action: share) {
          if minted == .asked {
            ProgressView().tint(Theme.contentOnAccent)
          } else {
            Label("Share link", systemImage: "square.and.arrow.up")
          }
        }
        .buttonStyle(Ink())
        .disabled(minted == .asked || workspace.app?.site == nil)
        .listRowInsets(EdgeInsets())
        .listRowBackground(Color.clear)
      } footer: {
        Footer(
          workspace.app?.site == nil
            ? "This build names no web address for links, so it can't make one."
            : "Share opens AirDrop and Messages. Each link adds one person. Turn a link off to stop anyone joining with it.")
      }
      if case .shown(let link, let joins) = minted {
        Section {
          CodeView(text: link)
            .frame(maxWidth: .infinity)
            .padding(.vertical, Theme.spaceMd)
        } header: {
          Header("Scan to join")
        } footer: {
          Footer(
            "Someone beside you can scan this with their camera to join as \(joins.label). It's the link you just shared, so it adds one person too.")
        }
      }
    }
    if let open, !open.results.isEmpty {
      Section {
        ForEach(open.results) { link in
          HStack(spacing: Theme.spaceMd) {
            VStack(alignment: .leading, spacing: 2) {
              Text("Joins as \(link.role.label)").foregroundStyle(Theme.contentPrimary)
              Text("Made \(when(link._creationTime))").font(.subheadline).foregroundStyle(Theme.contentSecondary)
            }
            Spacer(minLength: 0)
            Button("Turn off") {
              Task { await workspace.run("invites:remove", ["id": link.id]) }
            }
            .buttonStyle(.borderless)
            .foregroundStyle(Theme.contentPrimary)
          }
        }
      } header: {
        Header("Open links")
      }
    }
  }

  private func share() {
    guard let site = workspace.app?.site else { return }
    let joins = role
    minted = .asked
    Task {
      do {
        let link = try await workspace.invite(space.id, as: joins, site: site)
        minted = .shown(link: link, role: joins)
      } catch {
        minted = .failed(Self.refusal(error))
      }
    }
  }

  /// A refusal of an invite link as the person reads it.
  private static func refusal(_ error: Error) -> Failure {
    let failure = Failure(error)
    switch failure.code {
    case .unheld?: return Failure(message: "You're offline. Share a link once you're back online.")
    case .invalidArgument?:
      return Failure(
        message: "This space has no keys of its own yet, so it can't take an invite link. Spaces you make with New space can.")
    default: return failure
    }
  }
}

private struct MemberLine: View {
  let workspace: Workspace
  let space: SpaceModel
  let member: MemberRow
  let me: Bool
  /// Whether this space has no owner but this account's, so its own role neither changes nor leaves.
  let alone: Bool
  /// Why this device has not verified the member, nil once it has.
  let unverified: KeysState.Unverified.Kind?
  let verify: () -> Void

  var body: some View {
    HStack(spacing: Theme.spaceMd) {
      PersonMark(user: member.user, name: member.name, size: 28)
      VStack(alignment: .leading, spacing: 2) {
        Text(me ? "You" : member.name).foregroundStyle(Theme.contentPrimary)
        if space.kind == .private, !me {
          switch unverified {
          case nil:
            Text("Verified").font(.subheadline).foregroundStyle(Theme.contentSecondary)
          case .unpinned:
            Button("Verify in person", action: verify)
              .font(.subheadline.weight(.medium)).foregroundStyle(Theme.contentPrimary)
              .buttonStyle(.borderless)
          case .changed:
            Button("Key changed · verify again", action: verify)
              .font(.subheadline.weight(.medium)).foregroundStyle(Theme.contentError)
              .buttonStyle(.borderless)
          }
        }
      }
      Spacer(minLength: 0)
      if space.role == .owner, space.writable, !(me && alone) {
        Menu {
          Picker("Role", selection: Binding(get: { member.role }, set: { set($0) })) {
            ForEach(Role.allCases) { Text($0.label).tag($0) }
          }
          if space.editable {
            Divider()
            Button(me ? "Leave space" : "Remove from space", role: .destructive) {
              Task {
                await workspace.run(
                  "members:remove", ["id": member.id], refusal: me ? { Failure($0) } : Failure.removing)
              }
            }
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
        } else if let failure = workspace.keys.failed {
          FailureRow(failure: failure) { workspace.keys.reopen() }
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
  @State private var scan = Scan.idle

  /// Where the last read code stands: none yet, being checked, or answered in words.
  private enum Scan {
    case idle, asked, answered(String)
  }

  var body: some View {
    VStack(spacing: Theme.spaceMd) {
      if Scanner.available {
        Scanner { text in
          if case .asked = scan { return }
          scan = .asked
          Task {
            scan = .answered(await workspace.unlock(text) ?? "Verified. Sealed pages now go to them.")
          }
        }
        .frame(height: 280)
        .clipShape(RoundedRectangle(cornerRadius: Theme.cornerGroup, style: .continuous))
      } else {
        Button("Type their code") { workspace.sheet = .scan(.verify) }.buttonStyle(Ink())
      }
      if case .answered(let result) = scan {
        Text(result).font(.footnote).foregroundStyle(Theme.contentPrimary)
      }
    }
  }
}
