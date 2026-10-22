import ConvexEmbeddedHost
import Foundation

/// What performs a store's effects, called on the core's own thread with each effect copied out of
/// the library: each starts its IO and returns. `app` takes the reply holding every other effect of
/// a turn in order (a failed reply once the store failed).
protocol CorePerformer: AnyObject {
  func connect(socket: UInt32, url: String, client: String)
  func send(socket: UInt32, message: String)
  func close(socket: UInt32)
  func auth(op: UInt32, provider: UInt32, refresh: Bool)
  func upload(op: UInt32, upload: Wire.Upload)
  func download(op: UInt32, url: String, chunk: UInt32)
  func cancel(op: UInt32)
  func fetch(op: UInt32, request: Wire.FetchRequest)
  func app(_ reply: [UInt8])
}

/// The application's pack, placed on the device: its manifest's path (the root the core runs
/// every handler from), the hashes of its module graph and schema, and its store's schema as the
/// core's binding encodes it.
struct Placed {
  let root: String
  let graph: String
  let schema: String
  let store: [UInt8]
}

/// One store's core, reached through the library's C ABI (`crates/host/src/abi/c`): the only file of this
/// package that does. Its core runs on a thread the library owns; every call here returns at once
/// or answers through its completion on that thread, but `frame` and `chunk`, which wait on it and
/// are called only from threads that serve nothing else.
final class Core: Wire.Transport, Sendable {
  let handle: UInt64

  private init(handle: UInt64) {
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

  /// Opens the store at `path`, its effects reaching `performer`, which the library holds until
  /// the store has closed.
  static func open(
    path: String, identity: String, performer: CorePerformer,
    opened: @escaping (Result<Core, Error>) -> Void
  ) {
    var table = CemPerformer(
      context: retained(performer),
      connect: { context, effect in
        guard let effect = effect?.pointee else { return }
        performing(context)?.connect(
          socket: effect.socket, url: text(effect.url), client: text(effect.convex_client_header))
      },
      send: { context, effect in
        guard let effect = effect?.pointee else { return }
        performing(context)?.send(socket: effect.socket, message: text(effect.message))
      },
      close: { context, effect in
        guard let effect = effect?.pointee else { return }
        performing(context)?.close(socket: effect.socket)
      },
      auth: { context, effect in
        guard let effect = effect?.pointee else { return }
        performing(context)?.auth(
          op: effect.op, provider: effect.provider, refresh: effect.force_refresh_token)
      },
      upload: { context, effect in
        guard let effect = effect?.pointee else { return }
        performing(context)?.upload(
          op: effect.op,
          upload: Wire.Upload(
            size: effect.upload.size, contentType: optionalText(effect.upload.content_type),
            uploadUrl: text(effect.upload.upload_url)))
      },
      download: { context, effect in
        guard let effect = effect?.pointee else { return }
        performing(context)?.download(op: effect.op, url: text(effect.url), chunk: effect.chunk)
      },
      cancel: { context, effect in
        guard let effect = effect?.pointee else { return }
        performing(context)?.cancel(op: effect.op)
      },
      fetch: { context, effect in
        guard let effect = effect?.pointee else { return }
        let request = effect.request
        let headers = UnsafeBufferPointer(start: request.headers, count: Int(request.headers_len))
          .map { Wire.Header(name: text($0.name), value: text($0.value)) }
        performing(context)?.fetch(
          op: effect.op,
          request: Wire.FetchRequest(
            url: text(request.url), method: text(request.method), headers: headers,
            body: request.body.ptr == nil ? nil : bytes(request.body)))
      },
      app: { context, buffer in
        performing(context)?.app(owned(buffer))
      },
      release: { context in
        guard let context else { return }
        Unmanaged<Box<CorePerformer>>.fromOpaque(context).release()
      })
    cem_open_path(
      path, path, identity, &table,
      retained(opened),
      { context, handle, error in
        let opened: (Result<Core, Error>) -> Void = taken(context)
        if error.len > 0 { return opened(.failure(failure(error))) }
        opened(.success(Core(handle: handle)))
      })
  }

  /// Places the application's pack the build put in the directory `origin` in the directory `dir`,
  /// each section verified as it is copied, once.
  static func place(
    origin: String, dir: String, placed: @escaping (Result<Placed, Error>) -> Void
  ) {
    let root = URL(fileURLWithPath: dir).appendingPathComponent("manifest").path
    cem_place(
      dir, nil, 0, origin, nil, retained(Placing(root: root, placed: placed)),
      { context, placement, error in
        let placing: Placing = taken(context)
        guard let placement = placement?.pointee, error.len == 0 else {
          return placing.placed(.failure(failure(error)))
        }
        placing.placed(
          .success(
            Placed(
              root: placing.root, graph: text(placement.graph), schema: text(placement.schema),
              store: bytes(placement.store))))
      })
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

  /// Queues `inputs`, each a `CoreInput` in turn, for the core's next turn.
  func give(_ inputs: [Wire.CoreInput]) throws {
    let out = Wire.Writer()
    for input in inputs { try Wire.writeInput(out, input) }
    var error = CemBuffer(ptr: nil, len: 0, capacity: 0)
    out.finish().withUnsafeBufferPointer { cem_give(handle, $0.baseAddress, UInt($0.count), &error) }
    if error.len > 0 { throw failure(error) }
  }

  /// Hands the replication driver one frame of `socket`, waiting until it took it; whether it
  /// still reads.
  func frame(socket: UInt32, text: String) throws -> Bool {
    var error = CemBuffer(ptr: nil, len: 0, capacity: 0)
    var message = text
    let taken = message.withUTF8 { cem_frame(handle, socket, $0.baseAddress, UInt($0.count), &error) }
    if error.len > 0 { throw failure(error) }
    return taken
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

  /// The value encoding of the Convex value the Convex JSON `json` spells.
  static func value(json: String) throws -> [UInt8] {
    var error = CemBuffer(ptr: nil, len: 0, capacity: 0)
    var text = json
    let buffer = text.withUTF8 { cem_json_read($0.baseAddress, UInt($0.count), &error) }
    if error.len > 0 { throw failure(error) }
    return owned(buffer)
  }

  /// The Convex JSON of the value `encoded` encodes.
  static func json(_ encoded: [UInt8]) throws -> String {
    var error = CemBuffer(ptr: nil, len: 0, capacity: 0)
    let buffer = encoded.withUnsafeBufferPointer { cem_json_write($0.baseAddress, UInt($0.count), &error) }
    if error.len > 0 { throw failure(error) }
    return String(decoding: owned(buffer), as: UTF8.self)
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

private struct Placing {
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

private func bytes(_ slice: CemSlice) -> [UInt8] {
  guard let pointer = slice.ptr else { return [] }
  return Array(UnsafeBufferPointer(start: pointer, count: Int(slice.len)))
}

private func text(_ slice: CemSlice) -> String {
  String(decoding: UnsafeBufferPointer(start: slice.ptr, count: Int(slice.len)), as: UTF8.self)
}

private func optionalText(_ slice: CemSlice) -> String? {
  slice.ptr == nil ? nil : text(slice)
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
