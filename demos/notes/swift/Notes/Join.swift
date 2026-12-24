import ConvexEmbedded
import SwiftUI

/// An invite link opened (docs/spec/sync/keys.yaml, Invited), over the workspace once someone is
/// signed in. Opening it files the join with the link's text (`keys.unlock`), which answers the
/// invite's token; the app's row of the invite is read by that token: who invited, who is in the
/// space, and one button, which runs the application's own join (`spaces.join`), whose membership
/// row admits it.
struct JoinScreen: View {
  enum Stage: Equatable {
    case asked
    case opened(String)
    case failed(Failure)
  }

  let app: AppModel
  let workspace: Workspace
  let invitation: Invitation
  @State private var opening = Stage.asked

  var body: some View {
    ZStack {
      Theme.backgroundSecondary.ignoresSafeArea()
      switch opening {
      case .asked:
        LoadingState()
      case .opened(let token):
        Invited(app: app, workspace: workspace, token: token)
      case .failed(let failure):
        Stopped(title: "This invite didn't open", failure: failure, again: retry, leave: { app.invitation = nil })
      }
    }
    .task(id: invitation) { await open() }
  }

  private func open() async {
    opening = .asked
    do {
      if let unlocked = try await workspace.open(invite: invitation.text) {
        opening = .opened(unlocked.token)
      } else {
        opening = .failed(Failure(message: "This isn't an invite link. Open the whole link you were sent."))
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
private func refusal(_ error: Error) -> Failure {
  let failure = Failure(error)
  if failure.code == .unheld { return .said("You're offline. Join once you're back online.", code: failure.code?.rawValue) }
  if failure.code == .invalidArgument || failure.thrown == "NOT_FOUND" {
    return Failure(message: "Someone already joined with this link, or it was turned off. Ask for a new one.")
  }
  return failure
}

/// A run of the application's join.
private enum Attempt: Equatable {
  case idle
  case asked
  case failed(Failure)
}

/// The invite `token` names, as the app's row of it says: none until the inviter's device wrote
/// the row, and again once someone joined by the link or it was turned off. The join spends the
/// link, so while it runs nothing reads the invite, and the space it answers opens.
private struct Invited: View {
  let app: AppModel
  let workspace: Workspace
  let token: String
  @State private var read: Live<InviteRead?>?
  @State private var joining = Attempt.idle

  var body: some View {
    Group {
      switch read?.state {
      case _ where joining == .asked:
        VStack {
          LoadingState()
          Button("Not now") { app.invitation = nil }.buttonStyle(Quiet())
        }
      case .ready(let answer?)?:
        InviteCard(app: app, workspace: workspace, token: token, answer: answer, joining: joining, join: join)
      case .ready(nil)?:
        Stopped(
          title: "This link doesn't work anymore",
          failure: Failure(message: "Someone already joined with it, or it was turned off. Ask for a new one."),
          leave: { app.invitation = nil })
      case .failed(let failure)?:
        Stopped(
          title: "This invite didn't open", failure: refusal(failure), again: { read?.reopen() },
          leave: { app.invitation = nil })
      case .unloaded?, nil:
        LoadingState()
      }
    }
    .onAppear {
      if read == nil { read = Live(workspace.client, "invites:get", ["token": token]) }
    }
    .onDisappear { read?.close() }
  }

  private func join() {
    joining = .asked
    Task {
      do {
        let space = try await workspace.join(token)
        app.invitation = nil
        workspace.show(.space(space))
      } catch {
        joining = .failed(refusal(error))
      }
    }
  }
}

/// Who invited, who is in it, and Join; Open for someone already in the space.
private struct InviteCard: View {
  let app: AppModel
  let workspace: Workspace
  let token: String
  let answer: InviteRead
  let joining: Attempt
  let join: () -> Void
  @State private var members: Pages<InvitedMember>?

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
      if case .failed(let failure) = joining {
        VStack(alignment: .leading, spacing: Theme.spaceXs) {
          Text(failure.message).font(.footnote).foregroundStyle(Theme.contentError)
          if let detail = failure.detail { Details(code: detail) }
        }
        .padding(.top, Theme.spaceMd)
      }
      if answer.member {
        Button("Open", action: open).buttonStyle(Ink()).padding(.top, Theme.spaceXl)
      } else {
        Button("Join", action: join).buttonStyle(Ink()).padding(.top, Theme.spaceXl)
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
    guard let title = answer.title, !title.isEmpty else { return "A sealed space" }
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

  private func open() {
    app.invitation = nil
    workspace.show(.space(answer.invite.space))
  }
}

/// An invite that can't go on: what happened, how to fix it, and the way back to Notes.
private struct Stopped: View {
  let title: String
  let failure: Failure
  var again: (() -> Void)?
  let leave: () -> Void

  var body: some View {
    VStack(alignment: .leading, spacing: 0) {
      Spacer()
      Text(title).font(.title2.weight(.semibold)).foregroundStyle(Theme.contentPrimary)
      Text(failure.message).font(.body).foregroundStyle(Theme.contentSecondary).padding(.top, Theme.spaceXs)
      if let detail = failure.detail { Details(code: detail).padding(.top, Theme.spaceXs) }
      if let again {
        Button("Try again", action: again).buttonStyle(Ink()).padding(.top, Theme.spaceXl)
        Button("Not now", action: leave).buttonStyle(Quiet()).padding(.top, Theme.spaceXs)
      } else {
        Button("Go to Home", action: leave).buttonStyle(Ink()).padding(.top, Theme.spaceXl)
      }
      Spacer()
      Spacer()
    }
    .frame(maxWidth: 420)
    .padding(.horizontal, Theme.spaceXl)
    .frame(maxWidth: .infinity)
  }
}
