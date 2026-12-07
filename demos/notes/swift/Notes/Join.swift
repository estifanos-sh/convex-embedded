import ConvexMobile
import SwiftUI

/// An invite link opened (docs/spec/sync/keys.yaml, Invited), over the workspace once someone is
/// signed in. Opening it files the join with the link's text (`keys.unlock`), which answers the
/// invite's token; the app's row of the invite is read by that token: who invited, who is in the
/// space, and one button, which runs the application's own join (`spaces.join`), whose membership
/// row admits it.
struct JoinScreen: View {
  enum Opening: Equatable {
    case opening
    case opened(String)
    case failed(String)
  }

  let app: AppModel
  let workspace: Workspace
  let invitation: Invitation
  @State private var opening = Opening.opening

  var body: some View {
    ZStack {
      Theme.backgroundSecondary.ignoresSafeArea()
      switch opening {
      case .opening:
        LoadingState()
      case .opened(let token):
        Invited(app: app, workspace: workspace, token: token)
      case .failed(let message):
        Stopped(title: "This invite didn't open", message: message, again: retry, leave: { app.invitation = nil })
      }
    }
    .task(id: invitation) { await open() }
  }

  private func open() async {
    opening = .opening
    do {
      if let unlocked = try await workspace.open(invite: invitation.text) {
        opening = .opened(unlocked.token)
      } else {
        opening = .failed("This isn't an invite link. Open the whole link you were sent.")
      }
    } catch {
      opening = .failed(refusal(error))
    }
  }

  private func retry() {
    Task { await open() }
  }
}

/// A refusal of an invite's opening or join as the person reads it.
private func refusal(_ error: Error) -> String {
  let failure = error as? Failure ?? Failure(error)
  if failure.code == .pending { return "You're offline. Join once you're back online." }
  if failure.code == .invalidArgument || thrown(error) == "NOT_FOUND" {
    return "Someone else joined with this link, or it was turned off. Ask for a new one."
  }
  return failure.message
}

/// The `code` of a `ConvexError` the application threw, nil for any other failure.
private func thrown(_ error: Error) -> String? {
  guard case .ConvexError(let data)? = error as? ClientError,
    case .string(let code)? = (try? JSONDecoder().decode(JSON.self, from: Data(data.utf8)))?["code"]
  else { return nil }
  return code
}

/// The invite `token` names, as the app's row of it says: none until the inviter's device wrote
/// the row, and again once someone else joined by the link or it was turned off.
private struct Invited: View {
  let app: AppModel
  let workspace: Workspace
  let token: String
  @State private var read: Live<InviteRead?>?

  var body: some View {
    Group {
      switch read?.state {
      case .ready(let answer?)?:
        InviteCard(app: app, workspace: workspace, token: token, answer: answer)
      case .ready(nil)?:
        Stopped(
          title: "This link doesn't work anymore",
          message: "Someone else joined with it, or it was turned off. Ask for a new one.",
          leave: { app.invitation = nil })
      case .failed(let failure)?:
        Stopped(
          title: "This invite didn't open", message: refusal(failure), again: { read?.reopen() },
          leave: { app.invitation = nil })
      case .loading?, nil:
        LoadingState()
      }
    }
    .onAppear {
      if read == nil { read = Live(workspace.client, "invites:get", ["token": token]) }
    }
    .onDisappear { read?.close() }
  }
}

/// Who invited, who is in it, and Join; Open for someone already in the space.
private struct InviteCard: View {
  enum Joining: Equatable {
    case idle
    case joining
    case failed(String)
  }

  let app: AppModel
  let workspace: Workspace
  let token: String
  let answer: InviteRead
  @State private var members: Pages<InvitedMember>?
  @State private var joining = Joining.idle

  var body: some View {
    VStack(alignment: .leading, spacing: 0) {
      Spacer()
      HStack(spacing: -10) {
        ForEach(members?.results ?? []) { member in
          PersonMark(user: member.user, name: member.name, size: 44)
            .overlay(Circle().stroke(Theme.backgroundSecondary, lineWidth: 2))
        }
      }
      .frame(height: 44)
      Text(named)
        .font(.largeTitle.bold())
        .foregroundStyle(Theme.contentPrimary)
        .padding(.top, Theme.spaceLg)
      Text(lede)
        .font(.body)
        .foregroundStyle(Theme.contentSecondary)
        .padding(.top, Theme.spaceXs)
      if case .failed(let message) = joining {
        Text(message).font(.footnote).foregroundStyle(Theme.contentError).padding(.top, Theme.spaceMd)
      }
      if answer.member {
        Button("Open", action: open).buttonStyle(Ink()).padding(.top, Theme.spaceXl)
      } else {
        Button(action: join) {
          if joining == .joining { ProgressView().tint(Theme.contentOnAccent) } else { Text("Join") }
        }
        .buttonStyle(Ink())
        .disabled(joining == .joining)
        .padding(.top, Theme.spaceXl)
        Button("Not now") { app.invitation = nil }.buttonStyle(Quiet()).padding(.top, Theme.spaceXs)
      }
      Spacer()
      Spacer()
      Text("Once you've joined, you and the others edit together directly, even with no internet when you're in the same place.")
        .font(.footnote)
        .foregroundStyle(Theme.contentSecondary)
    }
    .frame(maxWidth: 420)
    .padding(.horizontal, Theme.spaceXl)
    .padding(.bottom, Theme.spaceLg)
    .frame(maxWidth: .infinity)
    .onAppear {
      if members == nil { members = Pages(workspace.client, "invites:members", ["token": token], numItems: 8) }
    }
    .onDisappear { members?.close() }
  }

  private var named: String {
    guard let title = answer.title, !title.isEmpty else { return "A private space" }
    return title
  }

  /// "Robel invited you to edit. Robel and Alex are in it.", from the names loaded so far; "and
  /// others" while more remain. The space's page count no query answers, so the line names none.
  private var lede: String {
    if answer.member { return "You're already in this space." }
    let verb = answer.invite.role == .viewer ? "read" : "edit"
    let invited = "\(answer.invite.name) invited you to \(verb)."
    guard let members, !members.results.isEmpty else { return invited }
    let whole = members.status == .exhausted
    let names = members.results.map(\.name) + (whole ? [] : ["others"])
    let verbIn = names.count == 1 ? "is" : "are"
    return "\(invited) \(names.formatted(.list(type: .and))) \(verbIn) in it."
  }

  private func join() {
    joining = .joining
    Task {
      do {
        _ = try await workspace.join(token)
        open()
      } catch {
        joining = .failed(refusal(error))
      }
    }
  }

  private func open() {
    app.invitation = nil
    if let home = answer.home { workspace.show(.page(home)) } else { workspace.show(.space(answer.invite.space)) }
  }
}

/// An invite that can't go on: what happened, how to fix it, and the way back to Notes.
private struct Stopped: View {
  let title: String
  let message: String
  var again: (() -> Void)?
  let leave: () -> Void

  var body: some View {
    VStack(alignment: .leading, spacing: 0) {
      Spacer()
      Text(title).font(.title2.weight(.semibold)).foregroundStyle(Theme.contentPrimary)
      Text(message).font(.body).foregroundStyle(Theme.contentSecondary).padding(.top, Theme.spaceXs)
      if let again {
        Button("Try again", action: again).buttonStyle(Ink()).padding(.top, Theme.spaceXl)
        Button("Not now", action: leave).buttonStyle(Quiet()).padding(.top, Theme.spaceXs)
      } else {
        Button("Go to Notes", action: leave).buttonStyle(Ink()).padding(.top, Theme.spaceXl)
      }
      Spacer()
      Spacer()
    }
    .frame(maxWidth: 420)
    .padding(.horizontal, Theme.spaceXl)
    .frame(maxWidth: .infinity)
  }
}
