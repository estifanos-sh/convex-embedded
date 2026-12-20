import Combine
import ConvexEmbedded
import SwiftUI

/// A page's line while the deployment is out of reach and this device is linked directly to some
/// of the space's members (`watchPeers`, docs/spec/sync/peers.yaml, Observed): who edits together
/// now, and who gets it once this device is back online. A member is named by the user id the
/// space's verified keyring log names, with their mark; the name is the app's own `members` row for
/// that user. Held while its page shows: the device reports its rooms only while a subscriber
/// observes them.
@MainActor @Observable
final class Together {
  struct Line: Equatable {
    struct Mark: Equatable {
      let user: String
      let name: String
    }

    let marks: [Mark]
    let text: String
  }

  /// Nil until the device's first report.
  private(set) var rooms: [PeerRoom]?
  /// The room's members' rows (`members:named`), asked again when the room's members change.
  private(set) var members: Live<[MemberRow]>?
  @ObservationIgnored private var asked: [String] = []
  @ObservationIgnored private let client: ConvexClient
  @ObservationIgnored private let space: SpaceModel
  @ObservationIgnored private let user: String
  /// Reads each report of the device's rooms until `close()`.
  @ObservationIgnored private var watch: Task<Void, Never>?

  init(workspace: Workspace, space: SpaceModel) {
    self.space = space
    user = workspace.user
    client = workspace.client
    let client = workspace.client
    watch = Task { [weak self] in
      for await report in client.watchPeers().values {
        guard let self else { return }
        if self.rooms != report.rooms { self.rooms = report.rooms }
        self.ask()
      }
    }
  }

  private func ask() {
    let users = rooms?.first(where: { $0.audience == space.id.rawValue })?.members.map(\.user) ?? []
    guard users != asked else { return }
    asked = users
    members?.close()
    members = users.isEmpty ? nil : Live(client, "members:named", ["space": space.id, "users": users.map { $0 as ConvexEncodable? }])
  }

  var line: Line? {
    guard let room = rooms?.first(where: { $0.audience == space.id.rawValue }) else { return nil }
    let me = space.row.value?.member.user ?? user
    let names = Dictionary((members?.value ?? []).map { ($0.user, $0.name) }, uniquingKeysWith: { $1 })
    let name = { (member: PeerMember) in names[member.user] ?? "Someone" }
    let others = room.members.filter { $0.user != me }
    let direct = others.filter { $0.via != nil }
    let later = others.filter { $0.via == nil }
    let mine = room.members.contains { $0.user == me && $0.via != nil }
    guard !direct.isEmpty || mine else { return nil }
    let together = (mine ? ["your other device"] : []) + direct.map(name)
    var text = "Offline. You and \(together.formatted(.list(type: .and))) are editing directly"
    if later.isEmpty {
      text += "."
    } else {
      let verb = later.count == 1 ? "gets" : "get"
      text += "; \(later.map(name).formatted(.list(type: .and))) \(verb) it when you're back online."
    }
    return Line(marks: direct.map { Line.Mark(user: $0.user, name: name($0)) }, text: text)
  }

  func close() {
    watch?.cancel()
    watch = nil
    members?.close()
  }
}

/// The line itself, drawn only while offline and some member is linked directly.
struct TogetherLine: View {
  let connection: Connection
  let together: Together?

  var body: some View {
    if connection.link == .offline, let line = together?.line {
      HStack(alignment: .top, spacing: Theme.spaceSm) {
        if !line.marks.isEmpty {
          HStack(spacing: -6) {
            ForEach(line.marks, id: \.user) { mark in
              PersonMark(user: mark.user, name: mark.name, size: 22)
                .overlay(Circle().stroke(Theme.backgroundPrimary, lineWidth: 1.5))
            }
          }
        }
        Text(line.text)
          .font(.subheadline)
          .foregroundStyle(Theme.contentPrimary)
          .frame(maxWidth: .infinity, alignment: .leading)
      }
      .padding(Theme.spaceMd)
      .background(Theme.backgroundPrimary, in: RoundedRectangle(cornerRadius: Theme.cornerGroup, style: .continuous))
      .padding(.bottom, Theme.spaceSm)
      .accessibilityElement(children: .combine)
    }
  }
}
