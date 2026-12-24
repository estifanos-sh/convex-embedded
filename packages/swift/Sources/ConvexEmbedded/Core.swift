import Combine
import ConvexEmbeddedHost
import Foundation

/// docs/spec/runtime/calls.yaml, Exchange, Performed; docs/spec/runtime/swift.yaml, Reached
protocol CorePerformer: AnyObject {
  func perform(_ reply: [UInt8])
}

/// docs/spec/runtime/calls.yaml, Install
struct Placed {
  let root: String
  let graph: String
  let schema: String
}

/// docs/spec/runtime/swift.yaml, Reached
final class Core: Wire.Transport, Sendable {
  let handle: UInt64

  init(handle: UInt64) {
    self.handle = handle
  }

  /// docs/spec/runtime/swift.yaml, Reached
  static func admit() throws {
    var error = CemBuffer(ptr: nil, len: 0, capacity: 0)
    if !cem_admit(Wire.Contract.bridge, Wire.Contract.wire, Wire.Contract.storage, &error) {
      throw failure(error)
    }
  }

  /// docs/spec/runtime/swift.yaml, Reached
  static func open(
    path: String, name: String, identity: String, key: [UInt8], performer: CorePerformer,
    opened: @escaping (Result<Core, Error>) -> Void
  ) {
    var table = CemPerformer(
      context: retained(performer),
      perform: { context, effects in performing(context)?.perform(copied(effects)) },
      app: { context, buffer in performing(context)?.perform(owned(buffer)) },
      release: { context in
        guard let context else { return }
        Unmanaged<Box<CorePerformer>>.fromOpaque(context).release()
      })
    cem_open_path(
      path, name, identity, key, &table,
      retained(opened),
      { context, handle, error in
        let opened: (Result<Core, Error>) -> Void = taken(context)
        if error.len > 0 { return opened(.failure(failure(error))) }
        opened(.success(Core(handle: handle)))
      })
  }

  /// docs/spec/runtime/calls.yaml, Install; docs/spec/runtime/swift.yaml, Located
  static func map(root: String, placed: @escaping (Result<Placed, Error>) -> Void) {
    cem_map(
      root, retained(Placer(root: root, placed: placed)),
      { context, placement, error in
        let placing: Placer = taken(context)
        guard let placement = placement?.pointee, error.len == 0 else {
          return placing.placed(.failure(failure(error)))
        }
        placing.placed(
          .success(
            Placed(
              root: placing.root, graph: text(placement.graph), schema: text(placement.schema))))
      })
  }

  /// docs/spec/storage/cipher.md, Key; docs/spec/sync/keys.yaml, Slot
  static func storeSlot(_ name: String) -> String {
    String(decoding: owned(cem_store_slot(name)), as: UTF8.self)
  }

  /// docs/spec/sync/driver.yaml, Early
  static func dial(deployment: String, client: String) -> (url: String, client: String)? {
    let dialed = owned(cem_dial(deployment, client))
    guard let split = dialed.firstIndex(of: 0) else { return nil }
    return (
      String(decoding: dialed[..<split], as: UTF8.self),
      String(decoding: dialed[(split + 1)...], as: UTF8.self)
    )
  }

  /// docs/spec/runtime/swift.yaml, Reached
  func call(_ request: [UInt8]) async throws -> [UInt8] {
    await withCheckedContinuation { continuation in
      post(request) { continuation.resume(returning: $0) }
    }
  }

  func post(_ request: [UInt8], answered: @escaping ([UInt8]) -> Void) {
    request.withUnsafeBufferPointer { bytes in
      cem_call(
        handle, bytes.baseAddress, UInt(bytes.count), retained(answered),
        { context, reply in
          let answered: ([UInt8]) -> Void = taken(context)
          answered(owned(reply))
        })
    }
  }

  /// docs/spec/runtime/calls.yaml, Inputs; docs/spec/runtime/swift.yaml, Abandoned
  @discardableResult
  func give(_ inputs: [Wire.CoreInput]) throws -> UInt32 {
    let out = Wire.Writer()
    for input in inputs { try Wire.writeInput(out, input) }
    var error = CemBuffer(ptr: nil, len: 0, capacity: 0)
    let encoded = out.finish()
    let number = encoded.withUnsafeBufferPointer {
      cem_give(handle, $0.baseAddress, UInt($0.count), &error)
    }
    if inputs.contains(where: { if case .slotted(_, .some, _, _) = $0 { true } else { false } }) {
      Slot.wipe(encoded)
    }
    if error.len > 0 { throw failure(error) }
    return number
  }

  /// docs/spec/runtime/swift.yaml, Platform
  func network(online: Bool) {
    cem_network(handle, online)
  }

  /// docs/spec/runtime/swift.yaml, Reached, Socket
  func frame(socket: UInt32, text: String) throws -> String? {
    var error = CemBuffer(ptr: nil, len: 0, capacity: 0)
    var reason = CemBuffer(ptr: nil, len: 0, capacity: 0)
    var message = text
    let taken = message.withUTF8 {
      cem_frame(handle, socket, $0.baseAddress, UInt($0.count), &reason, &error)
    }
    let unread = owned(reason)
    if error.len > 0 { throw failure(error) }
    return taken ? nil : String(decoding: unread, as: UTF8.self)
  }

  /// docs/spec/runtime/calls.yaml, Upload; docs/spec/runtime/swift.yaml, Reached
  func chunk(op: UInt32, index: UInt32) throws -> Data? {
    var error = CemBuffer(ptr: nil, len: 0, capacity: 0)
    var start: UInt = 0
    let buffer = cem_transfer_chunk(handle, op, index, &start, &error)
    if error.len > 0 {
      cem_buffer_free(buffer)
      throw failure(error)
    }
    guard let pointer = buffer.ptr else { return nil }
    return Data(
      bytesNoCopy: pointer.advanced(by: Int(start)), count: Int(buffer.len) - Int(start),
      deallocator: .custom { _, _ in cem_buffer_free(buffer) })
  }

  /// docs/spec/runtime/swift.yaml, Transferred
  func append(op: UInt32, piece: Data) throws {
    let error = piece.withUnsafeBytes { raw in
      cem_transfer_append(handle, op, raw.bindMemory(to: UInt8.self).baseAddress, UInt(raw.count))
    }
    if error.len > 0 { throw failure(error) }
  }

  /// docs/spec/runtime/swift.yaml, Closed
  func close(_ closed: @escaping (Error?) -> Void) {
    cem_close(
      handle, retained(closed),
      { context, error in
        let closed: (Error?) -> Void = taken(context)
        closed(error.len > 0 ? failure(error) : nil)
      })
  }

  /// docs/spec/storage/owner.yaml, Suspended
  func suspend(_ suspended: @escaping (Error?) -> Void) {
    cem_suspend(
      handle, retained(suspended),
      { context, error in
        let suspended: (Error?) -> Void = taken(context)
        suspended(error.len > 0 ? failure(error) : nil)
      })
  }

  /// docs/spec/storage/owner.yaml, Suspended
  func resume(_ resumed: @escaping (Error?) -> Void) {
    cem_resume(
      handle, retained(resumed),
      { context, error in
        let resumed: (Error?) -> Void = taken(context)
        resumed(error.len > 0 ? failure(error) : nil)
      })
  }

  /// docs/spec/runtime/swift.yaml, Codec
  static func value(json: String) throws -> [UInt8] {
    var error = CemBuffer(ptr: nil, len: 0, capacity: 0)
    var text = json
    let buffer = text.withUTF8 { cem_json_read($0.baseAddress, UInt($0.count), &error) }
    if error.len > 0 { throw failure(error) }
    return owned(buffer)
  }
}

extension Wire {
  /// docs/spec/runtime/swift.yaml, Reached
  fileprivate struct Bridged: Decodable {
    let code: String?
    let refusal: String?
    let message: String
  }
}

private struct Placer {
  let root: String
  let placed: (Result<Placed, Error>) -> Void
}

private final class Box<T> {
  let value: T

  init(_ value: T) {
    self.value = value
  }
}

/// docs/spec/runtime/swift.yaml, Reached
private func retained<T>(_ value: T) -> UnsafeMutableRawPointer {
  Unmanaged.passRetained(Box(value)).toOpaque()
}

private func taken<T>(_ context: UnsafeMutableRawPointer?) -> T {
  // docs/spec/runtime/swift.yaml, Reached
  Unmanaged<Box<T>>.fromOpaque(context.unsafelyUnwrapped).takeRetainedValue().value
}

private func performing(_ context: UnsafeMutableRawPointer?) -> CorePerformer? {
  guard let context else { return nil }
  return Unmanaged<Box<CorePerformer>>.fromOpaque(context).takeUnretainedValue().value
}

private func text(_ slice: CemSlice) -> String {
  String(decoding: UnsafeBufferPointer(start: slice.ptr, count: Int(slice.len)), as: UTF8.self)
}

/// docs/spec/queries/watches.yaml, Taken; docs/spec/runtime/swift.yaml, Handed
final class Taken: @unchecked Sendable {
  private let hold = cem_hold_open()
  /// docs/spec/runtime/swift.yaml, Handed
  let transitions = PassthroughSubject<Void, Never>()
  /// docs/spec/runtime/swift.yaml, Published, Closed
  let lifetime: Lifetime
  /// docs/spec/mutations/optimistic.yaml, Native
  let optimism: Optimism
  private var state = State.idle

  /// docs/spec/runtime/swift.yaml, Handed
  private enum State {
    case idle
    case handed
  }

  init() {
    let lifetime = Lifetime()
    self.lifetime = lifetime
    optimism = Optimism(lifetime)
  }

  deinit {
    cem_hold_close(hold)
  }

  /// docs/spec/mutations/optimistic.yaml, Native
  func laid(_ handed: Bool) {
    guard handed else { return }
    state = .handed
    transitioned()
  }

  func make() -> Int64? {
    var landed: Int64 = 0
    return cem_hold_make(hold, &landed) ? landed : nil
  }

  /// docs/spec/runtime/kernel.yaml, Acked
  func applied() -> Int64? {
    var landed: Int64 = 0
    return cem_hold_applied(hold, &landed) ? landed : nil
  }

  /// docs/spec/queries/watches.yaml, Taken; docs/spec/runtime/swift.yaml, Handed
  func unmake() {
    guard cem_hold_unmake(hold) else { return }
    DispatchQueue.main.async {
      cem_hold_release(self.hold)
      self.relaid()
      self.transitioned()
    }
  }

  /// docs/spec/mutations/optimistic.yaml, Native
  func land(_ landed: Int64?, _ hands: [Hand], took: UInt32, settled: [Optimism.Settled]) {
    let subscribers = hands.map { UInt64($0.subscriber) }
    let contexts: [UnsafeMutableRawPointer?] = hands.map {
      $0.taken = self
      return Unmanaged.passRetained($0).toOpaque()
    }
    cem_hold_land(
      hold, landed != nil, landed ?? 0, took, subscribers, contexts, UInt(contexts.count), Self.handed,
      Self.released)
    relaid(settled)
    transitioned()
  }

  /// docs/spec/mutations/optimistic.yaml, Native
  func settle(_ settled: [Optimism.Settled]) {
    relaid(settled)
    transitioned()
  }

  /// docs/spec/mutations/optimistic.yaml, Native
  private func relaid(_ settled: [Optimism.Settled] = []) {
    var releases: UInt64 = 0
    let holding = cem_hold_held(hold, &releases)
    if MainActor.assumeIsolated({ optimism.land(settled, releases: releases, holding: holding) }) { state = .handed }
  }

  /// docs/spec/runtime/swift.yaml, Published, Handed
  func fail(_ finish: @escaping () -> Bool) {
    DispatchQueue.main.async {
      guard finish() else { return }
      self.state = .handed
      self.transitioned()
    }
  }

  func clear() {
    cem_hold_clear(hold)
  }

  /// docs/spec/runtime/swift.yaml, Handed
  private func transitioned() {
    guard case .handed = state else { return }
    state = .idle
    transitions.send()
  }

  private static let handed: CemHand = { context in
    guard let context else { return }
    let hand = Unmanaged<Hand>.fromOpaque(context).takeUnretainedValue()
    if hand.hand() { hand.taken?.state = .handed }
  }

  private static let released: CemReleased = { context, shown in
    guard let context else { return }
    let hand = Unmanaged<Hand>.fromOpaque(context).takeRetainedValue()
    if shown { hand.shown?() }
  }
}

/// docs/spec/queries/watches.yaml, Urls
final class Hand {
  let subscriber: UInt32
  let hand: () -> Bool
  let shown: (() -> Void)?
  weak var taken: Taken?

  init(subscriber: UInt32, hand: @escaping () -> Bool, shown: (() -> Void)?) {
    self.subscriber = subscriber
    self.hand = hand
    self.shown = shown
  }
}

/// docs/spec/runtime/swift.yaml, Reached
private func copied(_ slice: CemSlice) -> [UInt8] {
  guard let pointer = slice.ptr else { return [] }
  return Array(UnsafeBufferPointer(start: pointer, count: Int(slice.len)))
}

/// docs/spec/runtime/swift.yaml, Reached
private func owned(_ buffer: CemBuffer) -> [UInt8] {
  defer { cem_buffer_free(buffer) }
  guard let pointer = buffer.ptr else { return [] }
  return Array(UnsafeBufferPointer(start: pointer, count: Int(buffer.len)))
}

/// docs/spec/runtime/swift.yaml, Reached
private func failure(_ buffer: CemBuffer) -> Error {
  let text = owned(buffer)
  guard let bridged = try? JSONDecoder().decode(Wire.Bridged.self, from: Data(text)) else {
    return Wire.Refused(failure: Wire.Failure(message: String(decoding: text, as: UTF8.self)))
  }
  return Wire.Refused(
    failure: Wire.Failure(code: bridged.code, refusal: bridged.refusal, message: bridged.message))
}
