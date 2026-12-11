import Combine
import Foundation

/// docs/spec/sync/peers.yaml, Gated
public enum PeerRefusal: String, Equatable, Hashable, Sendable {
  case contract
  case schema
  case identity
  case limit
}

/// docs/spec/runtime/swift.yaml, Session
public enum SessionState: Equatable, Hashable, Sendable {
  case open(links: Int, refused: PeerRefusal?)
  case closed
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

/// docs/spec/sync/peers.yaml, Scope; docs/spec/runtime/swift.yaml, Session
public final class Session: @unchecked Sendable {
  private let client: MobileConvexClient
  private let current: CurrentValueSubject<SessionState, Never>
  /// docs/spec/runtime/swift.yaml, Session
  private let lock = NSRecursiveLock()
  private var phase = Phase.asked

  /// docs/spec/runtime/swift.yaml, Session
  private enum Phase {
    case asked
    case open(AnyCancellable)
    case closed
  }

  private init(client: MobileConvexClient, device: Host) {
    self.client = client
    current = CurrentValueSubject(Session.opened(device.shared.value))
    let followed = device.shared.sink { [weak self] state in self?.follow(Session.opened(state)) }
    lock.withLock {
      if case .asked = phase { phase = .open(followed) } else { followed.cancel() }
    }
  }

  /// docs/spec/runtime/swift.yaml, Session
  private static func opened(_ shared: SessionState) -> SessionState {
    guard case .open = shared else { return .open(links: 0, refused: nil) }
    return shared
  }

  /// docs/spec/runtime/swift.yaml, Session
  public static func open(_ client: ConvexClient) async throws -> Session {
    let embedded = client.ffiClient
    return Session(client: embedded, device: try await embedded.share(true))
  }

  /// docs/spec/runtime/swift.yaml, Session
  public func state() -> SessionState {
    current.value
  }

  /// docs/spec/runtime/swift.yaml, Session
  public func watchState() -> AnyPublisher<SessionState, Never> {
    current.eraseToAnyPublisher()
  }

  /// docs/spec/sync/peers.yaml, Scope; docs/spec/runtime/swift.yaml, Session
  public func close() async {
    let was = lock.withLock { () -> Phase in
      let was = phase
      switch was {
      case .closed: return was
      case .asked: break
      case .open(let followed): followed.cancel()
      }
      phase = .closed
      current.send(.closed)
      return was
    }
    if case .closed = was { return }
    _ = try? await client.share(false)
  }

  private func follow(_ state: SessionState) {
    lock.withLock {
      if case .closed = phase { return }
      guard current.value != state else { return }
      current.send(state)
    }
  }

  deinit {
    if case .open(let followed) = phase { followed.cancel() }
  }
}
