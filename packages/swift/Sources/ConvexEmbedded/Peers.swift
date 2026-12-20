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

  init(_ report: Wire.PeersReport) {
    links = Int(report.links)
    refused = report.refused.flatMap(PeerRefusal.init(rawValue:))
    rooms = report.rooms.map(PeerRoom.init)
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
