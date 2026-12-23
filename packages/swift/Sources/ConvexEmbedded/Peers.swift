import Foundation

/// docs/spec/sync/peers.yaml, Gated
public enum PeerRefusal: String, Equatable, Hashable, Sendable {
  case contract
  case schema
  case identity
  case limit
}

/// docs/spec/sync/peers.yaml, Observed; docs/spec/runtime/swift.yaml, Rooms
public struct PeersState: Equatable, Hashable, Sendable {
  public let links: Int
  public let refused: PeerRefusal?
  public let rooms: [PeerRoom]

  init(_ head: Wire.PeersHead, _ rooms: [PeerRoom]) {
    links = Int(head.links)
    refused = head.refused.flatMap(PeerRefusal.init(rawValue:))
    self.rooms = rooms
  }
}

/// docs/spec/sync/peers.yaml, Observed
struct Reported {
  private struct Name: Hashable, Comparable {
    let table: String
    let row: String

    init(_ scope: Wire.PeersScope) {
      table = scope.table ?? ""
      row = scope.row
    }

    static func < (a: Name, b: Name) -> Bool {
      (a.table, a.row) < (b.table, b.row)
    }
  }

  private struct Held {
    let name: Name
    let room: PeerRoom
  }

  private enum State {
    case unheard
    case heard(head: Wire.PeersHead, held: [Held])
  }

  private var state = State.unheard

  /// docs/spec/sync/peers.yaml, Observed
  mutating func take(_ report: Wire.PeersReport) -> PeersState? {
    let (head, held): (Wire.PeersHead, [Held])
    switch (report, state) {
    case (.whole(let first, let parts), _):
      (head, held) = (first, Self.merge([], parts))
    case (.moved(let next, let parts, let left), .heard(let stood, let before)):
      let moved = Set((left + parts.map(\.scope)).map(Name.init))
      (head, held) = (next ?? stood, Self.merge(before.filter { !moved.contains($0.name) }, parts))
    case (.moved, .unheard):
      return nil
    }
    state = .heard(head: head, held: held)
    return PeersState(head, held.map(\.room))
  }

  private static func merge(_ kept: [Held], _ parts: [Wire.PeersPart]) -> [Held] {
    let moved = parts.compactMap { part in
      part.room.map { Held(name: Name(part.scope), room: PeerRoom($0)) }
    }.sorted { $0.name < $1.name }
    var held: [Held] = []
    held.reserveCapacity(kept.count + moved.count)
    var at = kept.startIndex
    for next in moved {
      while at < kept.endIndex, kept[at].name < next.name {
        held.append(kept[at])
        at += 1
      }
      held.append(next)
    }
    held.append(contentsOf: kept[at...])
    return held
  }
}

/// docs/spec/sync/peers.yaml, Observed; docs/spec/runtime/swift.yaml, Rooms
public struct PeerRoom: Equatable, Hashable, Sendable {
  /// docs/spec/runtime/swift.yaml, Rooms
  public struct Device: Equatable, Hashable, Sendable {
    public let user: String
    public let device: String

    init(_ device: Wire.PeersDevice) {
      user = device.user
      self.device = device.device
    }
  }

  public let audience: String
  public let members: [PeerMember]
  public let deepest: Device?
  public let convicted: [Device]

  init(_ room: Wire.PeersRoom) {
    audience = room.audience
    members = room.members.map(PeerMember.init)
    deepest = room.deepest.map(Device.init)
    convicted = room.convicted.map(Device.init)
  }
}

/// docs/spec/sync/peers.yaml, Fingers; docs/spec/runtime/swift.yaml, Rooms
public struct PeerMember: Equatable, Hashable, Sendable {
  public let user: String
  public let held: Int
  public let heard: Int
  public let via: String?

  init(_ user: Wire.PeersUser) {
    self.user = user.user
    held = Int(user.held)
    heard = Int(user.heard)
    via = user.via
  }
}
