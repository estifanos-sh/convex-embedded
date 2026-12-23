import Foundation
import Network
import Security
import os

/// docs/spec/runtime/swift.yaml, Queued, Platform
protocol Owner: AnyObject {
  var queue: DispatchQueue { get }
  var core: Core? { get }
  func give(_ input: Wire.CoreInput)
}

extension Owner {
  func run(_ work: @escaping () -> Void) {
    queue.async(execute: work)
  }
}

/// docs/spec/runtime/calls.yaml, Performed; docs/spec/runtime/native.yaml, Platform; docs/spec/runtime/swift.yaml, Platform
final class Platform {
  private unowned let owner: any Owner
  private let group: String?
  private let store: String?
  private(set) lazy var sockets = Sockets(owner: owner)
  private lazy var transfers = Transfers(owner: owner)
  private let reachability = NWPathMonitor()
  /// docs/spec/storage/durability.md, Marker
  private let slots = DispatchQueue(label: "dev.convex.embedded.slots", qos: .userInitiated)

  private static let launch = Logger(subsystem: "dev.convex.embedded", category: "launch")

  init(owner: any Owner, group: String?, store: String?) {
    self.owner = owner
    self.group = group
    self.store = store
  }

  static func mark(_ name: String) {
    launch.debug("launch \(name, privacy: .public)")
  }

  /// docs/spec/runtime/swift.yaml, Platform
  func watch() {
    reachability.pathUpdateHandler = { [weak owner] path in
      guard let owner else { return }
      owner.run { owner.core?.network(online: path.status == .satisfied) }
    }
    reachability.start(queue: owner.queue)
  }

  /// docs/spec/runtime/swift.yaml, Platform
  func perform(_ effect: Wire.CoreEffect) {
    switch effect {
    case .connect(let socket, let url, let client):
      Self.mark("connect")
      sockets.connect(socket: socket, url: url, client: client)
    case .send(let socket, let message): sockets.send(socket: socket, message: message)
    case .close(let socket): sockets.close(socket: socket)
    case .upload(let op, let upload): transfers.upload(op: op, upload: upload)
    case .download(let op, let url, let chunk): transfers.download(op: op, url: url, chunk: chunk)
    case .cancel(let op): transfers.cancel(op: op)
    case .fetch(let op, let request): transfers.fetch(op: op, request: request)
    case .slot(let op, let name, let synced, let count): slot(op: op, name: name, synced: synced, count: count)
    case .fill(let op, let name, let secret, let synced, let count):
      fill(op: op, name: name, secret: secret, synced: synced, count: count)
    case .empty(let op, let name, let synced): empty(op: op, name: name, synced: synced)
    case .mark(let op, let name, let count): mark(op: op, name: name, count: count)
    case .settle, .taken, .auth, .identity, .holder, .attend, .deposed, .moved, .trace, .span, .landed, .publish,
      .urls, .log, .tick, .status, .migrated, .ended, .terminal, .took, .browse, .keyed, .share, .listen,
      .unlisten, .dial, .transmit, .channel, .unlink, .advertise, .peers, .keys:
      return
    }
  }

  /// docs/spec/runtime/swift.yaml, Platform
  func close() {
    reachability.cancel()
    transfers.abort()
    sockets.closeAll()
  }

  /// docs/spec/sync/keys.yaml, Slot; docs/spec/runtime/swift.yaml, Keychain
  private func slot(op: UInt32, name: String, synced: Bool, count: UInt32?) {
    let (group, store) = (group, store)
    slots.async { [weak owner] in
      let input: Wire.CoreInput
      do {
        let slot = Slot(group: group, synced: synced, store: store)
        input = .slotted(op: op, secret: try count.map { try slot.device(name, count: $0) } ?? slot.read(name), marker: true)
      } catch {
        input = .slotted(op: op, failure: Wire.HostFailure(kind: .refused, message: "\(error)"), marker: true)
      }
      guard let owner else { return Self.wipe(input) }
      owner.run {
        owner.give(input)
        Self.wipe(input)
      }
    }
  }

  /// docs/spec/runtime/swift.yaml, Keychain
  private func fill(op: UInt32, name: String, secret: [UInt8], synced: Bool, count: UInt32?) {
    let (group, store) = (group, store)
    slots.async { [weak owner] in
      let input: Wire.CoreInput
      do {
        try Slot(group: group, synced: synced, store: store).fill(name, secret, count: count)
        input = .filled(op: op)
      } catch {
        input = .filled(op: op, failure: Wire.HostFailure(kind: .refused, message: "\(error)"))
      }
      Slot.wipe(secret)
      owner?.run { owner?.give(input) }
    }
  }

  /// docs/spec/runtime/swift.yaml, Keychain
  private func empty(op: UInt32, name: String, synced: Bool) {
    let (group, store) = (group, store)
    slots.async { [weak owner] in
      let input: Wire.CoreInput
      do {
        try Slot(group: group, synced: synced, store: store).empty(name)
        input = .emptied(op: op)
      } catch {
        input = .emptied(op: op, failure: Wire.HostFailure(kind: .refused, message: "\(error)"))
      }
      owner?.run { owner?.give(input) }
    }
  }

  /// docs/spec/storage/durability.md, Marker
  private func mark(op: UInt32, name: String, count: UInt32) {
    let store = store
    slots.async { [weak owner] in
      let input: Wire.CoreInput
      do {
        try Slot(store: store).mark(name, count)
        input = .marked(op: op)
      } catch {
        input = .marked(op: op, failure: Wire.HostFailure(kind: .refused, message: "\(error)"))
      }
      owner?.run { owner?.give(input) }
    }
  }

  /// docs/spec/runtime/swift.yaml, Keychain
  private static func wipe(_ input: Wire.CoreInput) {
    if case .slotted(_, let secret?, _, _) = input { Slot.wipe(secret) }
  }

  /// docs/spec/runtime/calls.yaml, Exchange
  static func effects(_ reply: [UInt8]) throws -> [Wire.CoreEffect] {
    try Wire.Reply.read(reply) { input in
      _ = try input.bool()
      if try input.bool() { _ = try input.f64() }
      var effects: [Wire.CoreEffect] = []
      while !input.done { effects.append(try Wire.readEffect(input)) }
      return effects
    }
  }

  /// docs/spec/storage/cipher.md, Key; docs/spec/runtime/swift.yaml, Keychain; docs/spec/runtime/host.yaml, Selected
  static func key(_ store: String, group: String?) throws -> [UInt8] {
    let name = Core.storeSlot(store)
    if let held = try Slot(group: group).read(name) {
      // docs/spec/runtime/swift.yaml, Keychain
      guard held.count == 32 else {
        Slot.wipe(held)
        throw Slot.Refused(status: errSecDecode)
      }
      return held
    }
    var drawn = [UInt8](repeating: 0, count: 32)
    let status = SecRandomCopyBytes(kSecRandomDefault, drawn.count, &drawn)
    guard status == errSecSuccess else { throw Slot.Refused(status: status) }
    do {
      try Slot(group: group).fill(name, drawn)
    } catch {
      Slot.wipe(drawn)
      throw error
    }
    return drawn
  }
}
