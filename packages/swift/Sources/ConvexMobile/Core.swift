import ConvexEmbeddedHost
import Foundation

/// What performs a store's effects, called on the core's own thread with each turn's reply copied
/// out of the library: the effects a platform performs, then every other effect of the turn, each
/// in order behind the turn's header (a failed reply once the store failed). It starts its IO and
/// returns.
protocol CorePerformer: AnyObject {
  func perform(_ reply: [UInt8])
}

/// The application's pack, placed on the device: its manifest's path (the root the core runs
/// every handler from, and whose schema its install sets the store up for) and the hashes of its
/// module graph and schema.
struct Placed {
  let root: String
  let graph: String
  let schema: String
}

/// One store's core, reached through the library's C ABI (`crates/host/src/abi/c`): the only file of this
/// package that does. Its core runs on a thread the library owns; every call here returns at once
/// or answers through its completion on that thread, but `frame` and `chunk`, which wait on it and
/// are called only from threads that serve nothing else.
final class Core: Wire.Transport, Sendable {
  let handle: UInt64

  init(handle: UInt64) {
    self.handle = handle
  }

  /// Admits the library for this package's contracts; one built from another package throws its
  /// `EMBEDDED_RUNTIME` failure.
  static func admit() throws {
    var error = CemBuffer(ptr: nil, len: 0, capacity: 0)
    if !cem_admit(Wire.Contract.bridge, Wire.Contract.wire, Wire.Contract.storage, &error) {
      throw failure(error)
    }
  }

  /// Opens the store at `path` under `key`, read from its slot, copied before this returns; its
  /// effects reach `performer`, which the library holds until the store has closed.
  static func open(
    path: String, identity: String, key: [UInt8], performer: CorePerformer,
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
      path, path, identity, key, &table,
      retained(opened),
      { context, handle, error in
        let opened: (Result<Core, Error>) -> Void = taken(context)
        if error.len > 0 { return opened(.failure(failure(error))) }
        opened(.success(Core(handle: handle)))
      })
  }

  /// Reads the application's pack whose manifest is `root` where the build put it, nothing copied.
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

  /// The name of the secret slot the store at `path` keeps its key in, read or filled before
  /// `open` (docs/spec/storage/cipher.md, Key).
  static func storeSlot(_ path: String) -> String {
    String(decoding: owned(cem_store_slot(path)), as: UTF8.self)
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

  /// Posts one encoded call to the core's thread; the reply settles on that thread.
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

  /// Queues `inputs`, each a `CoreInput` in turn, for the core's next turn; the number the core
  /// gave the last call or watch among them whose id was 0.
  @discardableResult
  func give(_ inputs: [Wire.CoreInput]) throws -> UInt32 {
    let out = Wire.Writer()
    for input in inputs { try Wire.writeInput(out, input) }
    var error = CemBuffer(ptr: nil, len: 0, capacity: 0)
    let encoded = out.finish()
    let number = encoded.withUnsafeBufferPointer {
      cem_give(handle, $0.baseAddress, UInt($0.count), &error)
    }
    if inputs.contains(where: { if case .slotted(_, .some, _) = $0 { true } else { false } }) {
      Slot.wipe(encoded)
    }
    if error.len > 0 { throw failure(error) }
    return number
  }

  /// Hands the replication client the device's reachability.
  func network(online: Bool) {
    cem_network(handle, online)
  }

  /// Hands the replication driver one frame of `socket`, waiting until it took it; nil while it
  /// still reads, else the core's reason it reads no more.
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

  /// The `index`th chunk the POST `op` sends, held in place where the store read it, or nil past
  /// the last.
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

  /// Appends one piece a download received to the stage the read `op` fills.
  func append(op: UInt32, piece: Data) throws {
    let error = piece.withUnsafeBytes { raw in
      cem_transfer_append(handle, op, raw.bindMemory(to: UInt8.self).baseAddress, UInt(raw.count))
    }
    if error.len > 0 { throw failure(error) }
  }

  /// Closes the store; `closed` is called once it has released its files.
  func close(_ closed: @escaping (Error?) -> Void) {
    cem_close(
      handle, retained(closed),
      { context, error in
        let closed: (Error?) -> Void = taken(context)
        closed(error.len > 0 ? failure(error) : nil)
      })
  }

  /// Lets the store's lease go at the process's suspension, once what was given before ran: the
  /// core holds everything after it until `resume` (docs/spec/storage/owner.yaml, Suspended).
  func suspend(_ suspended: @escaping (Error?) -> Void) {
    cem_suspend(
      handle, retained(suspended),
      { context, error in
        let suspended: (Error?) -> Void = taken(context)
        suspended(error.len > 0 ? failure(error) : nil)
      })
  }

  /// Takes the store's lease again, the core's thread waiting for any other process holding it.
  func resume(_ resumed: @escaping (Error?) -> Void) {
    cem_resume(
      handle, retained(resumed),
      { context, error in
        let resumed: (Error?) -> Void = taken(context)
        resumed(error.len > 0 ? failure(error) : nil)
      })
  }

  /// The value encoding of the Convex value the Convex JSON `json` spells.
  static func value(json: String) throws -> [UInt8] {
    var error = CemBuffer(ptr: nil, len: 0, capacity: 0)
    var text = json
    let buffer = text.withUTF8 { cem_json_read($0.baseAddress, UInt($0.count), &error) }
    if error.len > 0 { throw failure(error) }
    return owned(buffer)
  }
}

extension Wire {
  /// The failure of a native call that answered no record: the JSON text of its code, refusal and
  /// message (`binding::Failure::bridge`).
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

/// `value` held for a callback the library calls once, which takes it back with `taken`.
private func retained<T>(_ value: T) -> UnsafeMutableRawPointer {
  Unmanaged.passRetained(Box(value)).toOpaque()
}

private func taken<T>(_ context: UnsafeMutableRawPointer?) -> T {
  // The library hands back the context it was given, which `retained` made from a `Box<T>`.
  Unmanaged<Box<T>>.fromOpaque(context.unsafelyUnwrapped).takeRetainedValue().value
}

private func performing(_ context: UnsafeMutableRawPointer?) -> CorePerformer? {
  guard let context else { return nil }
  return Unmanaged<Box<CorePerformer>>.fromOpaque(context).takeUnretainedValue().value
}

private func text(_ slice: CemSlice) -> String {
  String(decoding: UnsafeBufferPointer(start: slice.ptr, count: Int(slice.len)), as: UTF8.self)
}

/// docs/spec/queries/watches.yaml, Taken
final class Taken: Sendable {
  private let hold = cem_hold_open()

  deinit {
    cem_hold_close(hold)
  }

  func make() -> Int64? {
    var landed: Int64 = 0
    return cem_hold_make(hold, &landed) ? landed : nil
  }

  func unmake() {
    guard cem_hold_unmake(hold) else { return }
    DispatchQueue.main.async { cem_hold_release(self.hold) }
  }

  func land(_ landed: Int64?, _ hands: [Hand], took: UInt32) {
    let subscribers = hands.map { UInt64($0.subscriber) }
    let contexts: [UnsafeMutableRawPointer?] = hands.map { Unmanaged.passRetained($0).toOpaque() }
    cem_hold_land(
      hold, landed != nil, landed ?? 0, took, subscribers, contexts, UInt(contexts.count), Self.handed,
      Self.released)
  }

  func clear() {
    cem_hold_clear(hold)
  }

  private static let handed: CemHand = { context in
    guard let context else { return }
    Unmanaged<Hand>.fromOpaque(context).takeUnretainedValue().hand()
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
  let hand: () -> Void
  let shown: (() -> Void)?

  init(subscriber: UInt32, hand: @escaping () -> Void, shown: (() -> Void)?) {
    self.subscriber = subscriber
    self.hand = hand
    self.shown = shown
  }
}

/// The bytes the library lent in `slice` for the call, copied out.
private func copied(_ slice: CemSlice) -> [UInt8] {
  guard let pointer = slice.ptr else { return [] }
  return Array(UnsafeBufferPointer(start: pointer, count: Int(slice.len)))
}

/// The bytes of a buffer the library handed over, which is freed here.
private func owned(_ buffer: CemBuffer) -> [UInt8] {
  defer { cem_buffer_free(buffer) }
  guard let pointer = buffer.ptr else { return [] }
  return Array(UnsafeBufferPointer(start: pointer, count: Int(buffer.len)))
}

/// The failure the library wrote into `buffer`, which is freed here.
private func failure(_ buffer: CemBuffer) -> Error {
  let text = owned(buffer)
  guard let bridged = try? JSONDecoder().decode(Wire.Bridged.self, from: Data(text)) else {
    return Wire.Refused(failure: Wire.Failure(message: String(decoding: text, as: UTF8.self)))
  }
  return Wire.Refused(
    failure: Wire.Failure(code: bridged.code, refusal: bridged.refusal, message: bridged.message))
}
