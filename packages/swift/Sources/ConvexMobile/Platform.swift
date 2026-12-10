import Foundation
import Network
import Security
import os

/// What a store's platform hands its completions to, on `queue`: the core while it takes inputs.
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

/// The IO ends a store's core asks of iOS (`BINDING_DECLARATION.performer`): the replication
/// socket, transfers and fetches, the secret slots and their markers, and the device's
/// reachability, each completion handed to its owner on the owner's queue. The library's `Host`
/// and React Native's module each perform a store's effects through one.
final class Platform {
  private unowned let owner: any Owner
  private let group: String?
  private let store: String?
  private(set) lazy var sockets = Sockets(owner: owner)
  private lazy var transfers = Transfers(owner: owner)
  private let reachability = NWPathMonitor()

  private static let launch = Logger(subsystem: "dev.convex.embedded", category: "launch")

  init(owner: any Owner, group: String?, store: String?) {
    self.owner = owner
    self.group = group
    self.store = store
  }

  static func mark(_ name: String) {
    launch.debug("launch \(name, privacy: .public)")
  }

  /// Hands the core the device's reachability until `close`: while the path is down it lets go of
  /// the socket and holds its reconnect clock.
  func watch() {
    reachability.pathUpdateHandler = { [weak owner] path in
      guard let owner else { return }
      owner.run { owner.core?.network(online: path.status == .satisfied) }
    }
    reachability.start(queue: owner.queue)
  }

  /// On the queue: performs one effect the core asks of the platform; any other is not its.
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
    default: return
    }
  }

  /// On the queue: the store closes, so no completion reaches the core again.
  func close() {
    reachability.cancel()
    transfers.abort()
    sockets.closeAll()
  }

  /// Reads the secret slot `name` off the queue, answered `slotted` (docs/spec/sync/keys.yaml,
  /// Slot); the seed read is wiped once the core was given it, and an owner gone meanwhile holds
  /// nothing of it.
  private func slot(op: UInt32, name: String, synced: Bool, count: UInt32?) {
    let (group, store) = (group, store)
    DispatchQueue.global(qos: .userInitiated).async { [weak owner] in
      let input: Wire.CoreInput
      do {
        let slot = Slot(group: group, synced: synced, store: store)
        input = .slotted(op: op, secret: try count.map { try slot.device(name, count: $0) } ?? slot.read(name))
      } catch {
        input = .slotted(op: op, failure: Wire.HostFailure(kind: .refused, message: "\(error)"))
      }
      guard let owner else { return Self.wipe(input) }
      owner.run {
        owner.give(input)
        Self.wipe(input)
      }
    }
  }

  /// Writes `secret` to the empty slot `name` off the queue, answered `filled`; the seed is wiped
  /// once written.
  private func fill(op: UInt32, name: String, secret: [UInt8], synced: Bool, count: UInt32?) {
    let (group, store) = (group, store)
    DispatchQueue.global(qos: .userInitiated).async { [weak owner] in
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

  /// Removes the slot `name` off the queue, answered `emptied`.
  private func empty(op: UInt32, name: String, synced: Bool) {
    let (group, store) = (group, store)
    DispatchQueue.global(qos: .userInitiated).async { [weak owner] in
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
    DispatchQueue.global(qos: .userInitiated).async { [weak owner] in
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

  /// Zeroes the seed `input` carries, if any, where it lies.
  private static func wipe(_ input: Wire.CoreInput) {
    if case .slotted(_, let secret?, _) = input { Slot.wipe(secret) }
  }

  /// The effects a turn released, behind the byte that says whether more is owed and the instant
  /// the core next wakes at.
  static func effects(_ reply: [UInt8]) throws -> [Wire.CoreEffect] {
    try Wire.Reply.read(reply) { input in
      _ = try input.bool()
      if try input.bool() { _ = try input.f64() }
      var effects: [Wire.CoreEffect] = []
      while !input.done { effects.append(try Wire.readEffect(input)) }
      return effects
    }
  }

  /// The key of the store at `path`, read from its slot in `group` before the open reads any byte
  /// (docs/spec/storage/cipher.md, Key): a slot that reads empty is filled with a key drawn for it
  /// before the store opens. Throws the Keychain's refusal, writing nothing.
  static func key(_ path: String, group: String?) throws -> [UInt8] {
    let name = Core.storeSlot(path)
    if let held = try Slot(group: group).read(name) {
      // `cem_open_path` reads 32 bytes from the key, and a Keychain item no fill wrote whole
      // cannot be filled again: its add is a duplicate.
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
