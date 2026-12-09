import Dispatch
import Foundation
import Network
import UniformTypeIdentifiers
import ConvexEmbeddedHost

/// URLSession has no way to switch its request and resource timeouts off: the largest value the
/// framework converts to milliseconds stands for none, so a transfer or a socket ends on its event.
private let unbounded = TimeInterval(Int32.max)

private func unboundedConfiguration() -> URLSessionConfiguration {
  let configuration = URLSessionConfiguration.default
  configuration.timeoutIntervalForRequest = unbounded
  configuration.timeoutIntervalForResource = unbounded
  return configuration
}

/// What the platform performs for the C++ TurboModule (`cpp/ConvexEmbeddedPlatform.h`): sockets,
/// transfers, files and React Native's blob module, over the store the library opened under each
/// handle. Every completion is called exactly once, from whichever queue finished.
@objc(ConvexEmbeddedApple)
public final class ConvexEmbeddedApple: NSObject {
  private static let storeQueue = DispatchQueue(
    label: "dev.convex.embedded.store",
    qos: .userInitiated,
    attributes: .concurrent
  )
  #if CONVEX_EMBEDDED_DIAGNOSTICS
  private static let hold = Hold()
  #endif

  private let lock = NSLock()
  private var stores: [UInt64: Store] = [:]
  private let blobs: () -> NSObject?
  private let files = Result { try Files.sweep() }

  /// `blobs` answers React Native's blob module (`RCTBlobManager`), which holds the bytes of every
  /// `Blob` JavaScript sees. It is reached by the module's name, since this pod links no React
  /// headers into Swift.
  @objc public init(blobs: @escaping () -> NSObject?) {
    self.blobs = blobs
    super.init()
  }

  @objc public func resolve(_ input: String) throws -> String {
    let url: URL
    if input.hasPrefix("/") {
      url = URL(fileURLWithPath: input)
    } else {
      let root = try FileManager.default.url(
        for: .applicationSupportDirectory,
        in: .userDomainMask,
        appropriateFor: nil,
        create: true
      )
      url = root.appendingPathComponent("ConvexEmbedded", isDirectory: true)
        .appendingPathComponent(input, isDirectory: false)
    }
    let directory = url.deletingLastPathComponent()
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    return url.path
  }

  /// The application bundle's resources, where the pod put the ICU data the module places beside
  /// a device pack.
  @objc public func resources() throws -> String {
    guard let path = Bundle.main.resourcePath else {
      throw NativeStoreException("The application bundle has no resources.")
    }
    return path
  }

  @objc public func opened(_ handle: UInt64) throws {
    let store = Store(handle: handle, files: Files.open(try files.get()))
    lock.lock()
    stores[handle] = store
    lock.unlock()
    store.watch()
  }

  @objc public func closing(_ handle: UInt64) {
    lock.lock()
    let store = stores.removeValue(forKey: handle)
    lock.unlock()
    store?.release()
  }

  /// The replication client's socket, owned here so its frames reach the client with no
  /// JavaScript between: each is read only once the client took the one before it.
  @objc public func socketOpen(
    _ handle: UInt64, id: Int, url: String, headers: [String: String],
    opened: @escaping (String?) -> Void
  ) {
    guard let store = try? find(handle) else { return opened("Native store is closed.") }
    store.sockets.open(id, url: url, headers: headers, frame: { text in
      #if CONVEX_EMBEDDED_DIAGNOSTICS
      Self.hold.pass()
      #endif
      guard let socket = UInt32(exactly: id) else {
        throw NativeStoreException("The websocket id \(id) is outside u32.")
      }
      return try store.frame(socket, text)
    }, opened: opened)
  }

  @objc public func socketGone(_ handle: UInt64, id: Int, gone: @escaping (NSNumber?, String) -> Void) {
    guard let store = try? find(handle) else { return gone(nil, "Native store is closed.") }
    store.sockets.gone(id, gone: gone)
  }

  @objc public func socketSend(_ handle: UInt64, id: Int, message: String) {
    try? find(handle).sockets.send(id, message: message)
  }

  @objc public func socketClose(_ handle: UInt64, id: Int, code: Int, reason: String) {
    try? find(handle).sockets.close(id, code: code, reason: reason)
  }

  @objc public func exportFile(
    _ handle: UInt64, key: String, op: Int, size: Int, contentType: String?,
    done: @escaping (String?, String?) -> Void
  ) {
    Self.storeQueue.async {
      do {
        done(nil, try self.find(handle).exportFile(key, op: op, size: size, contentType: contentType))
      } catch {
        done(Self.text(error), nil)
      }
    }
  }

  @objc public func releaseFile(_ handle: UInt64, url: String) {
    try? find(handle).files.release(url)
  }

  @objc public func importBlob(
    _ handle: UInt64, blobId: String, offset: Int, size: Int, op: Int, chunk: Int,
    done: @escaping (String?) -> Void
  ) {
    Self.storeQueue.async {
      do {
        guard let blobs = self.blobs() else {
          throw NativeStoreException("React Native's blob module is unavailable.")
        }
        try self.find(handle).importBlob(
          blobs, blobId: blobId, offset: offset, size: size, op: op, chunk: chunk
        )
        done(nil)
      } catch {
        done(Self.text(error))
      }
    }
  }

  /// Answers the blob's id and size, or no id when the store no longer holds the file's bytes.
  @objc public func exportBlob(
    _ handle: UInt64, key: String, op: Int, size: Int,
    done: @escaping (String?, String?, Double) -> Void
  ) {
    Self.storeQueue.async {
      do {
        guard let blobs = self.blobs() else {
          throw NativeStoreException("React Native's blob module is unavailable.")
        }
        let answer = try self.find(handle).exportBlob(blobs, key: key, op: op, size: size)
        done(nil, answer?.blobId, answer?.size ?? 0)
      } catch {
        done(Self.text(error), nil, 0)
      }
    }
  }

  @objc public func upload(
    _ handle: UInt64, url: String, contentType: String?, op: Int, size: Int,
    done: @escaping (String?, Int, String) -> Void
  ) {
    Self.storeQueue.async {
      do {
        let answer = try self.find(handle).upload(url, contentType: contentType, op: op, size: size)
        done(nil, answer.status, answer.body)
      } catch {
        done(Self.text(error), 0, "")
      }
    }
  }

  @objc public func download(
    _ handle: UInt64, url: String, op: Int, chunk: Int, done: @escaping (String?, Int) -> Void
  ) {
    Self.storeQueue.async {
      do {
        done(nil, try self.find(handle).download(url, op: op, chunk: chunk))
      } catch {
        done(Self.text(error), 0)
      }
    }
  }

  @objc public func cancelDownload(_ handle: UInt64, op: UInt32) {
    try? find(handle).transfers.cancel(op)
  }

  /// An action's fetch, redirects not followed: the action's `fetch` follows them itself, as
  /// Convex's runtime does. Answers the failure, or the status, the headers' names and values, the
  /// body and the URL that answered.
  @objc public func fetch(
    _ method: String, url: String, names: [String], values: [String], body: Data?,
    done: @escaping (String?, Int, [String], [String], Data, String) -> Void
  ) {
    guard let target = URL(string: url) else {
      return done("The fetch URL is invalid.", 0, [], [], Data(), "")
    }
    var request = URLRequest(url: target)
    request.timeoutInterval = unbounded
    request.httpMethod = method
    for (name, value) in zip(names, values) { request.addValue(value, forHTTPHeaderField: name) }
    request.httpBody = body
    Self.fetching.dataTask(with: request) { data, response, error in
      guard let response = response as? HTTPURLResponse else {
        return done(error?.localizedDescription ?? "The fetch answered no response.", 0, [], [], Data(), "")
      }
      var names: [String] = []
      var values: [String] = []
      for (name, value) in response.allHeaderFields {
        names.append(String(describing: name).lowercased())
        values.append(String(describing: value))
      }
      done(nil, response.statusCode, names, values, data ?? Data(), response.url?.absoluteString ?? url)
    }.resume()
  }

  private static let fetching = URLSession(
    configuration: unboundedConfiguration(),
    delegate: Unredirected(),
    delegateQueue: nil
  )

  /// What the secret slot `name` holds (docs/spec/sync/keys.yaml, Slot), nil when it is empty: the
  /// Keychain item `Slot.swift` reads, in the access group `group` when one is given. The seed is
  /// lent to `done` for the call, then wiped.
  @objc public func slotRead(
    _ store: String, name: String, synced: Bool, group: String?, count: NSNumber?,
    done: @escaping (String?, NSMutableData?) -> Void
  ) {
    Self.storeQueue.async {
      do {
        let slot = Slot(group: group, synced: synced, store: store)
        let read = try count.map { try slot.device(name, count: $0.uint32Value) } ?? slot.read(name)
        guard let secret = read else { return done(nil, nil) }
        let lent = NSMutableData(bytes: secret, length: secret.count)
        Slot.wipe(secret)
        done(nil, lent)
        lent.resetBytes(in: NSRange(location: 0, length: lent.length))
      } catch {
        done(Self.refused(error), nil)
      }
    }
  }

  /// A slot read's refusal as the typed failure record the store's open rejects with: the
  /// Keychain's every answer but `errSecItemNotFound` is `EMBEDDED_STORAGE`, which a retry may
  /// clear, but `errSecMissingEntitlement`, a group the entitlements do not grant, which is the
  /// client's `keychainAccessGroup` refused, `EMBEDDED_INVALID_ARGUMENT`.
  private static func refused(_ error: Error) -> String {
    let entitled = (error as? Slot.Refused)?.status != errSecMissingEntitlement
    let record = [
      "code": entitled ? "EMBEDDED_STORAGE" : "EMBEDDED_INVALID_ARGUMENT",
      "message": String(describing: error),
    ]
    guard let data = try? JSONSerialization.data(withJSONObject: record) else { return text(error) }
    return String(decoding: data, as: UTF8.self)
  }

  /// Writes `secret` to the empty slot `name` in the access group `group` when one is given,
  /// wiping `secret` and the copy made of it once written.
  @objc public func slotFill(
    _ store: String, name: String, synced: Bool, group: String?, secret: NSMutableData,
    count: NSNumber?, done: @escaping (String?) -> Void
  ) {
    Self.storeQueue.async {
      let bytes = [UInt8](UnsafeRawBufferPointer(start: secret.bytes, count: secret.length))
      secret.resetBytes(in: NSRange(location: 0, length: secret.length))
      defer { Slot.wipe(bytes) }
      do {
        try Slot(group: group, synced: synced, store: store).fill(name, bytes, count: count?.uint32Value)
        done(nil)
      } catch {
        done(String(describing: error))
      }
    }
  }

  /// Removes the slot `name` in the access group `group` when one is given, for a reset of its store
  /// or the core's `empty`; an absent slot is empty already.
  @objc public func slotEmpty(
    _ store: String, name: String, synced: Bool, group: String?, done: @escaping (String?) -> Void
  ) {
    Self.storeQueue.async {
      do {
        try Slot(group: group, synced: synced, store: store).empty(name)
        done(nil)
      } catch {
        done(String(describing: error))
      }
    }
  }

  /// docs/spec/storage/durability.md, Marker
  @objc public func slotMark(_ store: String, name: String, count: UInt32, done: @escaping (String?) -> Void) {
    Self.storeQueue.async {
      do {
        try Slot(store: store).mark(name, count)
        done(nil)
      } catch {
        done(String(describing: error))
      }
    }
  }

  #if CONVEX_EMBEDDED_DIAGNOSTICS
  /// `task_info(TASK_VM_INFO)`'s `phys_footprint` and `ledger_phys_footprint_peak`, in bytes, or
  /// nothing when the call fails. They are what the system's memory limit acts on.
  @objc public func memory() -> [Double] {
    var info = task_vm_info_data_t()
    var count = mach_msg_type_number_t(
      MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<integer_t>.size
    )
    let result = withUnsafeMutablePointer(to: &info) { pointer in
      pointer.withMemoryRebound(to: integer_t.self, capacity: Int(count)) { raw in
        task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), raw, &count)
      }
    }
    guard result == KERN_SUCCESS else { return [] }
    return [Double(info.phys_footprint), Double(info.ledger_phys_footprint_peak)]
  }

  /// Diagnostics build: while held, no socket hands the replication client a frame, so its reader
  /// stops as it does behind a slow client.
  @objc public func hold(_ closed: Bool) {
    if closed { Self.hold.close() } else { Self.hold.open() }
  }
  #endif

  private func find(_ handle: UInt64) throws -> Store {
    lock.lock()
    defer { lock.unlock() }
    guard let store = stores[handle] else { throw NativeStoreException("Native store is closed.") }
    return store
  }

  private static func text(_ error: Error) -> String {
    (error as? NativeStoreException)?.reason ?? error.localizedDescription
  }
}

/// Answers each redirect with none, so the response that redirects is the one a fetch answers.
private final class Unredirected: NSObject, URLSessionTaskDelegate {
  func urlSession(
    _ session: URLSession, task: URLSessionTask,
    willPerformHTTPRedirection response: HTTPURLResponse, newRequest request: URLRequest,
    completionHandler: @escaping (URLRequest?) -> Void
  ) {
    completionHandler(nil)
  }
}

func consume(_ buffer: inout CemBuffer, fallback: String) -> String {
  defer {
    cem_buffer_free(buffer)
    buffer = CemBuffer(ptr: nil, len: 0, capacity: 0)
  }
  guard buffer.len > 0, let pointer = buffer.ptr else { return fallback }
  return String(decoding: UnsafeBufferPointer(start: pointer, count: Int(buffer.len)), as: UTF8.self)
}

struct NativeStoreException: Error {
  let reason: String

  init(_ reason: String) {
    self.reason = reason
  }
}

final class Store {
  private let lock = NSLock()
  private var handle: UInt64?
  let files: Files
  let transfers = Transfers()
  let sockets = Sockets()
  private let reachability = NWPathMonitor()

  init(handle: UInt64, files: Files) {
    self.handle = handle
    self.files = files
  }

  /// Hands the replication client the device's reachability until `release`: while the path is
  /// down its core lets go of the socket and holds its reconnect clock. A store already closed
  /// ignores a change.
  func watch() {
    reachability.pathUpdateHandler = { [weak self] path in
      guard let self, let handle = try? self.openHandle() else { return }
      cem_network(handle, path.status == .satisfied)
    }
    reachability.start(queue: DispatchQueue(label: "dev.convex.embedded.reachability"))
  }

  /// POSTs the `size` bytes the POST `op` sends to `uploadUrl`, read a chunk at a time as
  /// URLSession takes the body, and answers the response's status and body. Nothing but its
  /// answer ends it: the core keeps that answer across its replication client's end.
  func upload(_ uploadUrl: String, contentType: String?, op: Int, size: Int) throws -> (status: Int, body: String) {
    let handle = try openHandle()
    guard let url = URL(string: uploadUrl) else {
      throw NativeStoreException("The upload URL is invalid.")
    }
    var request = URLRequest(url: url)
    request.timeoutInterval = unbounded
    request.httpMethod = "POST"
    request.setValue(String(size), forHTTPHeaderField: "Content-Length")
    if let contentType { request.setValue(contentType, forHTTPHeaderField: "Content-Type") }
    guard let op = UInt32(exactly: op) else {
      throw NativeStoreException("The upload names no operation.")
    }
    let answer = try transfers.run(request, body: { index in
      try Self.chunk(handle, op: op, index: index)
    })
    return (answer.status, String(decoding: answer.body, as: UTF8.self))
  }

  /// GETs `url` and appends its body to the stage the read `op` fills in the pieces it receives,
  /// answering the response's status; a failure's body is not appended.
  func download(_ url: String, op: Int, chunk: Int) throws -> Int {
    let handle = try openHandle()
    guard let target = URL(string: url), let op = UInt32(exactly: op) else {
      throw NativeStoreException("The download URL is invalid.")
    }
    var request = URLRequest(url: target)
    request.timeoutInterval = unbounded
    return try transfers.run(request, download: op, sink: { piece in
      try piece.withUnsafeBytes { try Self.transfer(handle, op: op, piece: $0) }
    }).status
  }

  /// Appends the `size` bytes at `offset` of React Native's blob `blobId` to the stage the
  /// transfer `op` fills, each piece of `chunk` bytes (the last one shorter) read in place from the
  /// bytes `blobs` holds.
  func importBlob(_ blobs: NSObject, blobId: String, offset: Int, size: Int, op: Int, chunk: Int) throws {
    let handle = try openHandle()
    guard let op = UInt32(exactly: op) else {
      throw NativeStoreException("The transfer is invalid.")
    }
    let resolve = NSSelectorFromString("resolve:")
    guard blobs.responds(to: resolve) else {
      throw NativeStoreException("React Native's blob module cannot resolve a Blob.")
    }
    // `new Blob(parts)` writes its bytes by a call the blob module runs later on its own queue,
    // which nothing orders before this one; a read queued behind it finds them written.
    let queue = NSSelectorFromString("methodQueue")
    if blobs.responds(to: queue),
      let methods = blobs.perform(queue)?.takeUnretainedValue() as? DispatchQueue
    {
      methods.sync {}
    }
    // The blob is resolved whole, which answers the module's own data: `createFromParts:` holds
    // it as `NSMutableData`, whose every subrange Foundation takes from a copy of all of it.
    try autoreleasepool {
      let whole: NSDictionary = ["blobId": blobId]
      guard
        let data = blobs.perform(resolve, with: whole)?.takeUnretainedValue() as? NSData,
        offset >= 0, size >= 0, offset + size <= data.length
      else {
        throw NativeStoreException("The Blob's bytes are no longer held.")
      }
      try withExtendedLifetime(data) {
        let bytes = UnsafeRawBufferPointer(start: data.bytes, count: data.length)
        var at = offset
        while at < offset + size {
          let length = min(max(chunk, 1), offset + size - at)
          try Self.transfer(
            handle, op: op, piece: UnsafeRawBufferPointer(rebasing: bytes[at..<at + length])
          )
          at += length
        }
      }
    }
  }

  /// Hands React Native's blob module the `size` bytes the transfer `op` reads, the file `key`
  /// names, answering the blob's id and size, or nil when the store no longer holds them all. The blob module holds them mapped
  /// from the file the store's export of `key` wrote (`Files`), which a URL of the same file
  /// shares: mapped file pages are the kernel's to drop and read again, so a Blob a read hands out
  /// costs the app no memory of its own, where a copy would hold the whole file until Hermes
  /// collects the Blob.
  func exportBlob(_ blobs: NSObject, key: String, op: Int, size: Int) throws -> (blobId: String, size: Double)? {
    let store = NSSelectorFromString("store:")
    guard blobs.responds(to: store) else {
      throw NativeStoreException("React Native's blob module cannot store a Blob.")
    }
    let handle = try openHandle()
    guard let op = UInt32(exactly: op), let size = UInt64(exactly: size) else {
      throw NativeStoreException("The transfer is invalid.")
    }
    guard let data = try files.map(key, write: { path in try Self.export(handle, op: op, size: size, path: path) }) else {
      return nil
    }
    guard let blobId = blobs.perform(store, with: data)?.takeUnretainedValue() as? String else {
      throw NativeStoreException("React Native's blob module did not store the file.")
    }
    return (blobId, Double(data.length))
  }

  private static func chunk(_ handle: UInt64, op: UInt32, index: UInt32) throws -> Data? {
    var error = CemBuffer(ptr: nil, len: 0, capacity: 0)
    var start: UInt = 0
    let buffer = cem_transfer_chunk(handle, op, index, &start, &error)
    guard error.len == 0 else {
      cem_buffer_free(buffer)
      throw NativeStoreException(consume(
        &error,
        fallback: "Rust storage could not read the file."
      ))
    }
    cem_buffer_free(error)
    guard let pointer = buffer.ptr else { return nil }
    // The chunk is handed to the stream in place; Rust frees it when the Data is released.
    return Data(
      bytesNoCopy: pointer.advanced(by: Int(start)),
      count: Int(buffer.len) - Int(start),
      deallocator: .custom { _, _ in cem_buffer_free(buffer) }
    )
  }

  private static func transfer(_ handle: UInt64, op: UInt32, piece: UnsafeRawBufferPointer) throws {
    var failure = cem_transfer_append(
      handle, op, piece.bindMemory(to: UInt8.self).baseAddress, UInt(piece.count)
    )
    guard failure.len == 0 else {
      throw NativeStoreException(consume(
        &failure,
        fallback: "Rust storage could not append the download."
      ))
    }
    cem_buffer_free(failure)
  }

  /// A `file://` URL of the file `key` names, whose `size` bytes the transfer `op` reads, or nil
  /// when the store no longer holds them all.
  func exportFile(_ key: String, op: Int, size: Int, contentType: String?) throws -> String? {
    let handle = try openHandle()
    guard let op = UInt32(exactly: op), let size = UInt64(exactly: size) else {
      throw NativeStoreException("The transfer is invalid.")
    }
    return try files.link(key, contentType: contentType, write: { path in
      try Self.export(handle, op: op, size: size, path: path)
    })?.absoluteString
  }

  /// Writes the `size` bytes the transfer `op` reads to `path`, answering whether the store held
  /// them all.
  private static func export(_ handle: UInt64, op: UInt32, size: UInt64, path: String) throws -> Bool {
    var error = CemBuffer(ptr: nil, len: 0, capacity: 0)
    let exported = path.withCString { pathPointer in
      cem_export_file(handle, op, size, pathPointer, &error)
    }
    guard error.len == 0 else {
      throw NativeStoreException(consume(
        &error,
        fallback: "Rust storage could not write the file out."
      ))
    }
    cem_buffer_free(error)
    return exported
  }

  /// Hands the replication driver one frame of `socket`, waiting until it took it on its credit:
  /// `nil` once taken, else the core's reason it reads no more, which the socket closes with. Only
  /// a socket's own receive thread calls it.
  func frame(_ socket: UInt32, _ message: String) throws -> String? {
    let handle = try openHandle()
    var reason = CemBuffer(ptr: nil, len: 0, capacity: 0)
    var error = CemBuffer(ptr: nil, len: 0, capacity: 0)
    var text = message
    let taken = text.withUTF8 { bytes in
      cem_frame(handle, socket, bytes.baseAddress, UInt(bytes.count), &reason, &error)
    }
    guard error.len == 0 else {
      cem_buffer_free(reason)
      throw NativeStoreException(consume(
        &error,
        fallback: "Rust storage could not take the frame."
      ))
    }
    cem_buffer_free(error)
    let unread = consume(&reason, fallback: "")
    return taken ? nil : unread
  }

  /// Ends what the platform holds for the store; the library closes the store itself.
  func release() {
    lock.lock()
    let current = handle
    handle = nil
    lock.unlock()
    guard current != nil else { return }
    reachability.cancel()
    transfers.abortDownloads()
    sockets.closeAll()
    files.clear()
  }

  func openHandle() throws -> UInt64 {
    lock.lock()
    defer { lock.unlock() }
    guard let handle else { throw NativeStoreException("Native store is closed.") }
    return handle
  }
}

/// The files `getUrl` handed out for one store, in a cache directory of its own. A file's bytes are
/// written out once and shared: each URL handed out is a link of its own to that one export, and
/// each Blob a read hands out maps it. A URL lives until the runtime releases it (no watch names
/// it, its file was deleted, or the partition moved) or the store closes, and the export until
/// nothing links or maps it; the platform starts by removing what an earlier one left.
final class Files {
  private let directory: URL
  private let lock = NSLock()
  /// Each file's export, by the file's key, and the key each URL handed out links, by its path.
  private var exports: [String: Export] = [:]
  private var links: [String: String] = [:]

  /// One file's bytes as written out, and how many URLs and Blobs hold them.
  private struct Export {
    let file: URL
    var holders: Int
  }

  private init(directory: URL) {
    self.directory = directory
  }

  static func sweep() throws -> URL {
    let root = try FileManager.default.url(
      for: .cachesDirectory,
      in: .userDomainMask,
      appropriateFor: nil,
      create: true
    ).appendingPathComponent("ConvexEmbedded/files", isDirectory: true)
    try? FileManager.default.removeItem(at: root)
    return root
  }

  static func open(_ root: URL) -> Files {
    Files(directory: root.appendingPathComponent(UUID().uuidString, isDirectory: true))
  }

  /// A new link to the export of `key`, named with `contentType`'s extension, or nil when `write`
  /// finds no bytes to write it from.
  func link(_ key: String, contentType: String?, write: (String) throws -> Bool) throws -> URL? {
    guard let export = try hold(key, write: write) else { return nil }
    let link = try next(contentType: contentType)
    do {
      try FileManager.default.linkItem(at: export, to: link)
    } catch {
      letGo(key)
      throw error
    }
    lock.lock()
    links[link.standardizedFileURL.path] = key
    lock.unlock()
    return link
  }

  /// The bytes of the export of `key`, mapped, holding it until they are released, or nil when
  /// `write` finds no bytes to write it from.
  func map(_ key: String, write: (String) throws -> Bool) throws -> NSData? {
    guard let export = try hold(key, write: write) else { return nil }
    do {
      return try Self.mapped(export) { [weak self] in self?.letGo(key) }
    } catch {
      letGo(key)
      throw error
    }
  }

  func release(_ url: String) {
    guard let file = URL(string: url), file.isFileURL else { return }
    lock.lock()
    let key = links.removeValue(forKey: file.standardizedFileURL.path)
    lock.unlock()
    guard let key else { return }
    try? FileManager.default.removeItem(at: file)
    letGo(key)
  }

  func clear() {
    lock.lock()
    exports.removeAll()
    links.removeAll()
    lock.unlock()
    try? FileManager.default.removeItem(at: directory)
  }

  /// The export of `key`, written by `write` when none is held, with one more holder.
  private func hold(_ key: String, write: (String) throws -> Bool) throws -> URL? {
    lock.lock()
    if var export = exports[key] {
      export.holders += 1
      exports[key] = export
      lock.unlock()
      return export.file
    }
    lock.unlock()
    let file = try next(contentType: nil)
    guard try write(file.path) else { return nil }
    lock.lock()
    defer { lock.unlock() }
    if var export = exports[key] {
      try? FileManager.default.removeItem(at: file)
      export.holders += 1
      exports[key] = export
      return export.file
    }
    exports[key] = Export(file: file, holders: 1)
    return file
  }

  /// Lets go of one holder of the export of `key`, removing it once none is left.
  private func letGo(_ key: String) {
    lock.lock()
    guard var export = exports[key] else { return lock.unlock() }
    export.holders -= 1
    if export.holders > 0 {
      exports[key] = export
      return lock.unlock()
    }
    exports[key] = nil
    lock.unlock()
    try? FileManager.default.removeItem(at: export.file)
  }

  private func next(contentType: String?) throws -> URL {
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    let file = directory.appendingPathComponent(UUID().uuidString, isDirectory: false)
    guard
      let contentType,
      let type = UTType(mimeType: contentType),
      let fileExtension = type.preferredFilenameExtension
    else { return file }
    return file.appendingPathExtension(fileExtension)
  }

  /// The bytes of `file`, mapped read-only, calling `released` once they are unmapped.
  private static func mapped(_ file: URL, released: @escaping () -> Void) throws -> NSData {
    let descriptor = Darwin.open(file.path, O_RDONLY)
    guard descriptor >= 0 else {
      throw NativeStoreException("The exported file could not be opened: \(errno)")
    }
    defer { Darwin.close(descriptor) }
    var status = stat()
    guard fstat(descriptor, &status) == 0 else {
      throw NativeStoreException("The exported file could not be read: \(errno)")
    }
    let length = Int(status.st_size)
    guard length > 0 else {
      released()
      return NSData()
    }
    guard let bytes = mmap(nil, length, PROT_READ, MAP_PRIVATE, descriptor, 0), bytes != MAP_FAILED
    else {
      throw NativeStoreException("The exported file could not be mapped: \(errno)")
    }
    return NSData(bytesNoCopy: bytes, length: length) { pointer, length in
      munmap(pointer, length)
      released()
    }
  }
}

/// The uploads and downloads of one store, each its own URLSession task whose bytes move between
/// the network and the store a piece at a time and never reach JavaScript. Only the downloads are
/// held to cancel: an upload ends by its answer alone.
final class Transfers {
  private let lock = NSLock()
  private var downloads: [UInt32: URLSessionTask] = [:]

  /// Runs `request` to its end: an upload's body read from `body` a chunk at a time, the pieces of
  /// the download `download` handed to `sink` as they arrive. Answers the status and, without a
  /// sink, the body.
  func run(
    _ request: URLRequest,
    download: UInt32? = nil,
    body: ((UInt32) throws -> Data?)? = nil,
    sink: ((Data) throws -> Void)? = nil
  ) throws -> (status: Int, body: Data) {
    let transfer = Transfer(body: body, sink: sink)
    let queue = OperationQueue()
    queue.maxConcurrentOperationCount = 1
    let session = URLSession(configuration: unboundedConfiguration(), delegate: transfer, delegateQueue: queue)
    defer { session.finishTasksAndInvalidate() }
    let task = body == nil
      ? session.dataTask(with: request)
      : session.uploadTask(withStreamedRequest: request)
    if let download {
      lock.lock()
      downloads[download] = task
      lock.unlock()
    }
    defer {
      if let download {
        lock.lock()
        if downloads[download] === task { downloads[download] = nil }
        lock.unlock()
      }
    }
    task.resume()
    return try transfer.wait()
  }

  /// Cancels the download the core abandoned; its answer still follows.
  func cancel(_ op: UInt32) {
    lock.lock()
    let task = downloads[op]
    lock.unlock()
    task?.cancel()
  }

  /// Cancels every download in flight: the store closed.
  func abortDownloads() {
    lock.lock()
    let tasks = Array(downloads.values)
    lock.unlock()
    for task in tasks { task.cancel() }
  }
}

/// One task's delegate: it hands URLSession a stream of the upload's chunks, sinks a download's
/// bytes as they arrive, and signals once the task ends.
private final class Transfer: NSObject, URLSessionDataDelegate {
  private let body: ((UInt32) throws -> Data?)?
  private let sink: ((Data) throws -> Void)?
  private let done = DispatchSemaphore(value: 0)
  private var status = 0
  private var received = Data()
  private var failure: Error?

  init(body: ((UInt32) throws -> Data?)?, sink: ((Data) throws -> Void)?) {
    self.body = body
    self.sink = sink
  }

  func wait() throws -> (status: Int, body: Data) {
    done.wait()
    if let failure { throw failure }
    return (status, received)
  }

  // URLSession asks again for a body after a redirect or an auth challenge, so each stream
  // starts from chunk 0.
  func urlSession(
    _ session: URLSession,
    task: URLSessionTask,
    needNewBodyStream completionHandler: @escaping (InputStream?) -> Void
  ) {
    guard let body else { return completionHandler(nil) }
    do {
      guard let first = try body(0) else { return completionHandler(InputStream(data: Data())) }
      var input: InputStream?
      var output: OutputStream?
      Stream.getBoundStreams(withBufferSize: first.count, inputStream: &input, outputStream: &output)
      guard let input, let output else { return completionHandler(nil) }
      Pump(output: output, first: first, next: body).start()
      completionHandler(input)
    } catch {
      failure = error
      task.cancel()
      completionHandler(nil)
    }
  }

  func urlSession(
    _ session: URLSession,
    dataTask: URLSessionDataTask,
    didReceive response: URLResponse,
    completionHandler: @escaping (URLSession.ResponseDisposition) -> Void
  ) {
    status = (response as? HTTPURLResponse)?.statusCode ?? 0
    completionHandler(.allow)
  }

  func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
    guard let sink else { return received.append(data) }
    guard (200..<300).contains(status), failure == nil else { return }
    do {
      try sink(data)
    } catch {
      failure = error
      dataTask.cancel()
    }
  }

  func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
    if failure == nil, let error { failure = error }
    done.signal()
  }
}

/// Writes an upload's chunks into the output half of a bound stream pair as it has room, on a
/// run loop of its own, then closes it.
private final class Pump: NSObject, StreamDelegate {
  private let output: OutputStream
  private let next: (UInt32) throws -> Data?
  private var pending: Data
  private var offset = 0
  private var index: UInt32 = 1
  private var done = false

  init(output: OutputStream, first: Data, next: @escaping (UInt32) throws -> Data?) {
    self.output = output
    self.pending = first
    self.next = next
  }

  func start() {
    Thread { [self] in
      output.delegate = self
      output.schedule(in: .current, forMode: .default)
      output.open()
      while !done { RunLoop.current.run(mode: .default, before: .distantFuture) }
    }.start()
  }

  func stream(_ stream: Stream, handle event: Stream.Event) {
    switch event {
    case .hasSpaceAvailable: write()
    case .errorOccurred, .endEncountered: finish()
    default: break
    }
  }

  private func write() {
    if offset == pending.count {
      guard let chunk = try? next(index) else { return finish() }
      pending = chunk
      offset = 0
      index += 1
    }
    let written = pending.withUnsafeBytes { raw -> Int in
      guard let base = raw.bindMemory(to: UInt8.self).baseAddress else { return 0 }
      return output.write(base + offset, maxLength: pending.count - offset)
    }
    guard written >= 0 else { return finish() }
    offset += written
  }

  private func finish() {
    done = true
    output.close()
    output.remove(from: .current, forMode: .default)
  }
}

#if CONVEX_EMBEDDED_DIAGNOSTICS
/// A gate the diagnostics close to keep every socket's reader waiting before it hands a frame on.
final class Hold {
  private let condition = NSCondition()
  private var closed = false

  func close() {
    condition.lock()
    closed = true
    condition.unlock()
  }

  func open() {
    condition.lock()
    closed = false
    condition.broadcast()
    condition.unlock()
  }

  func pass() {
    condition.lock()
    while closed { condition.wait() }
    condition.unlock()
  }
}
#endif

/// The replication client's sockets, by the id the JavaScript host gave each.
final class Sockets {
  private let lock = NSLock()
  private var sockets: [Int: Socket] = [:]

  func open(
    _ id: Int,
    url: String,
    headers: [String: String],
    frame: @escaping (String) throws -> String?,
    opened: @escaping (String?) -> Void
  ) {
    guard let target = URL(string: url) else {
      return opened("The websocket URL is invalid.")
    }
    var request = URLRequest(url: target)
    request.timeoutInterval = unbounded
    for (name, value) in headers { request.setValue(value, forHTTPHeaderField: name) }
    let socket = Socket(request: request, frame: frame, opened: opened) { [weak self] socket in
      self?.forget(id, socket)
    }
    lock.lock()
    sockets[id] = socket
    lock.unlock()
    socket.start()
  }

  func gone(_ id: Int, gone: @escaping (NSNumber?, String) -> Void) {
    guard let socket = find(id) else { return gone(nil, "websocket closed") }
    socket.whenGone(gone)
  }

  func send(_ id: Int, message: String) throws {
    guard let socket = find(id) else { throw NativeStoreException("websocket is not connected") }
    socket.send(message)
  }

  func close(_ id: Int, code: Int, reason: String) {
    lock.lock()
    let socket = sockets.removeValue(forKey: id)
    lock.unlock()
    socket?.close(code: code, reason: reason)
  }

  func closeAll() {
    lock.lock()
    let open = Array(sockets.values)
    sockets.removeAll()
    lock.unlock()
    for socket in open { socket.close(code: 1001, reason: "the store closed") }
  }

  private func forget(_ id: Int, _ socket: Socket) {
    lock.lock()
    if sockets[id] === socket { sockets[id] = nil }
    lock.unlock()
  }

  private func find(_ id: Int) -> Socket? {
    lock.lock()
    defer { lock.unlock() }
    return sockets[id]
  }
}

/// One `URLSessionWebSocketTask`, read one message at a time: the next `receive` is made only once
/// the replication client took the frame before it, so a slow client leaves frames in the TCP
/// connection and the server's send blocks, rather than frames queueing here. Measured
/// (2026-10-10, 100 MB offered): with no `receive` outstanding the task reads nothing past the
/// kernel's buffer, as `NWConnection` does, so the simpler API is used.
private final class Socket: NSObject, URLSessionWebSocketDelegate {
  private enum State {
    case asked(opened: (String?) -> Void, gone: ((NSNumber?, String) -> Void)?)
    case open(gone: ((NSNumber?, String) -> Void)?)
    case ended(reason: String, code: NSNumber?)
  }

  private let lock = NSLock()
  private let frame: (String) throws -> String?
  private let ended: (Socket) -> Void
  private var session: URLSession!
  private var task: URLSessionWebSocketTask!
  private var state: State

  init(
    request: URLRequest,
    frame: @escaping (String) throws -> String?,
    opened: @escaping (String?) -> Void,
    ended: @escaping (Socket) -> Void
  ) {
    self.frame = frame
    self.ended = ended
    state = .asked(opened: opened, gone: nil)
    super.init()
    // A queue of its own: its receive handler blocks until the client takes each frame.
    let queue = OperationQueue()
    queue.maxConcurrentOperationCount = 1
    session = URLSession(configuration: unboundedConfiguration(), delegate: self, delegateQueue: queue)
    task = session.webSocketTask(with: request)
    // A frame is as large as the deployment makes it (a transition chunk is at most 5 MB of
    // JSON, and an unsplit transition is bounded by its own size); only one is held at a time.
    task.maximumMessageSize = Int.max
  }

  func start() {
    task.resume()
  }

  func urlSession(
    _ session: URLSession,
    webSocketTask: URLSessionWebSocketTask,
    didOpenWithProtocol protocol: String?
  ) {
    lock.lock()
    var promise: ((String?) -> Void)?
    if case .asked(let opened, let gone) = state {
      promise = opened
      state = .open(gone: gone)
    }
    lock.unlock()
    promise?(nil)
    receive()
  }

  func urlSession(
    _ session: URLSession,
    webSocketTask: URLSessionWebSocketTask,
    didCloseWith closeCode: URLSessionWebSocketTask.CloseCode,
    reason: Data?
  ) {
    finish(reason.flatMap { String(data: $0, encoding: .utf8) } ?? "", code: closeCode.rawValue)
  }

  func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
    finish(error.map { "websocket error: \($0.localizedDescription)" } ?? "websocket closed")
  }

  private func receive() {
    task.receive { [weak self] result in
      guard let self else { return }
      switch result {
      case .success(.string(let text)):
        do {
          if let unread = try self.frame(text) {
            self.close(code: 1000, reason: unread)
          } else {
            self.receive()
          }
        } catch {
          let detail = (error as? NativeStoreException)?.reason ?? error.localizedDescription
          self.task.cancel(with: .internalServerError, reason: nil)
          self.finish("websocket error: \(detail)")
        }
      case .success:
        self.receive()
      case .failure(let error):
        self.finish("websocket error: \(error.localizedDescription)")
      }
    }
  }

  func send(_ message: String) {
    task.send(.string(message)) { [weak self] error in
      if let error { self?.finish("FailedToSendMessage: \(error.localizedDescription)") }
    }
  }

  /// One still connecting has no close to send and is cancelled, so a handshake that never
  /// answers keeps no connection.
  func close(code: Int, reason: String) {
    lock.lock()
    let asked = if case .asked = state { true } else { false }
    lock.unlock()
    if asked {
      task.cancel()
    } else {
      let closeCode = URLSessionWebSocketTask.CloseCode(rawValue: code) ?? .normalClosure
      task.cancel(with: closeCode, reason: reason.data(using: .utf8))
    }
    finish(reason.isEmpty ? "websocket closed with code \(code)" : reason)
  }

  func whenGone(_ gone: @escaping (NSNumber?, String) -> Void) {
    lock.lock()
    switch state {
    case .ended(let reason, let code):
      lock.unlock()
      return gone(code, reason)
    case .asked(let opened, _): state = .asked(opened: opened, gone: gone)
    case .open: state = .open(gone: gone)
    }
    lock.unlock()
  }

  /// Ends the socket once, with `text`: a connect still pending fails with it, and the host
  /// waiting on the socket's end hears it.
  private func finish(_ text: String, code: Int? = nil) {
    let framed = code.map { NSNumber(value: $0) }
    lock.lock()
    let held = state
    if case .ended = held { return lock.unlock() }
    state = .ended(reason: text, code: framed)
    lock.unlock()
    switch held {
    case .asked(let opened, let gone):
      opened(text)
      gone?(framed, text)
    case .open(let gone): gone?(framed, text)
    case .ended: return
    }
    ended(self)
    session.finishTasksAndInvalidate()
  }
}