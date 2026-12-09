import Combine
import Foundation

/// Why the latest link of a session was refused: an `EMBEDDED_PEER_REFUSED` reason
/// (docs/spec/sync/peers.yaml, Gated).
public enum PeerRefusal: String, Equatable, Hashable, Sendable {
  case contract
  case schema
  case identity
  case limit
}

/// Where a ``Session`` stands: open, with the member links whose handshake completed and the
/// reason the latest link was refused until a link opens, nil for none; or closed.
public enum SessionState: Equatable, Hashable, Sendable {
  case open(links: Int, refused: PeerRefusal?)
  case closed
}

/// A room this device is seated in (docs/spec/sync/peers.yaml, Observed): its audience row's id,
/// and each member account but this device alone, by the user id its verified keyring log names,
/// never the deployment's word; `deepest`, the device the room's unheld reference of greatest
/// depth blames (Checked), evidence and never proof, nil while none is held; and `convicted`, each
/// device a fork proof this device holds convicts (Forked).
public struct PeerRoom: Equatable, Hashable, Sendable {
  /// A device the report names: its user and its key, as `keys.devices()` lists it.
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

/// How far a member's edits have reached this device: the turns of its devices this device holds
/// and those it has heard of, and `via`, the user whose device carries them to this one (the
/// member itself when linked directly), nil while no link does.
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

/// A session this device shares with its principal's other signed-in devices, the members the
/// deployment's directory names (docs/spec/sync/peers.yaml, Members): while any session of the
/// store is open, each write of this device reaches the members it links to as it lands, and
/// theirs reach it, before the deployment answers; every link is found and dialed by the device
/// itself, and nothing a member does changes what the deployment decides.
///
/// Not in convex-swift; the TypeScript client's `Session` from `@estifanos-sh/convex-embedded/peer`.
/// Its links reach members on the local network through Bonjour, which needs the app's
/// `NSLocalNetworkUsageDescription` and `_convex-embedded._udp` in `NSBonjourServices`.
public final class Session: @unchecked Sendable {
  private let client: MobileConvexClient
  private let current: CurrentValueSubject<SessionState, Never>
  /// Guards `phase` and every send to `current`, so the state a handle reports moves with its phase;
  /// recursive because a subscriber may close the handle from the send it hears.
  private let lock = NSRecursiveLock()
  private var phase = Phase.asked

  /// Where this handle stands: open before its subscription to the store's `shared` is made, open
  /// following it, or closed.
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

  /// The state of this open handle as the store's `shared` names it: open while it is, whatever
  /// the core last told, since only the last handle's close closes the store's session.
  private static func opened(_ shared: SessionState) -> SessionState {
    guard case .open = shared else { return .open(links: 0, refused: nil) }
    return shared
  }

  /// Opens a session of `client`'s store, returned once its core holds the handle; it never waits
  /// on a peer, the network or sign-in. From then on, once the deployment's directory lists this
  /// device under the signed-in principal, each write it makes is shared.
  ///
  /// - Throws: ``ClientError/EmbeddedError(msg:code:refusal:)`` `EMBEDDED_CLOSED` for a client
  ///   already closed, `EMBEDDED_UNSUPPORTED` for one whose calls reach no store of this device.
  public static func open(_ client: ConvexClient) async throws -> Session {
    guard let embedded = client.ffiClient as? MobileConvexClient else {
      throw ClientError.EmbeddedError(
        msg: "a session needs a client over this device's store", code: .unsupported,
        refusal: nil)
    }
    return Session(client: embedded, device: try await embedded.share(true))
  }

  /// Where the session stands now.
  public func state() -> SessionState {
    current.value
  }

  /// Publishes the session's state: the current one first, then each move.
  public func watchState() -> AnyPublisher<SessionState, Never> {
    current.eraseToAnyPublisher()
  }

  /// Closes this handle of the session, returned once its core let it go; the last one's close
  /// drops every write of another member the deployment has not answered
  /// (docs/spec/sync/peers.yaml, Closed). A second close returns at once.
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
