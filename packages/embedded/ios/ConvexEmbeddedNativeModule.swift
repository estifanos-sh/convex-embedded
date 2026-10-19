import ExpoModulesCore
import Dispatch
import Foundation
import UniformTypeIdentifiers
import ConvexEmbeddedMobile

@ExpoModule("ConvexEmbeddedNative")
public final class ConvexEmbeddedNativeModule: Module {
  private static let storeQueue = DispatchQueue(
    label: "dev.convex.embedded.store",
    qos: .userInitiated,
    attributes: .concurrent
  )
  #if CONVEX_EMBEDDED_DIAGNOSTICS
  private static let hold = Hold()
  #endif

  // The module's JSI host functions: sets on `target` `docs`, which builds a page's documents in
  // the runtime (`src/expo/decoder.ts`), and `call` and `callSync`, the store's calls
  // (`src/expo/store.ts`).
  @JS
  func install(target: borrowing JavaScriptValue) throws {
    guard let runtime = try appContext?.runtime else {
      throw NativeStoreException("The JavaScript runtime is gone.")
    }
    runtime.withUnsafePointee { raw in
      target.withUnsafePointee { value in
        ConvexEmbeddedRowsInstall(raw, value)
        ConvexEmbeddedCallsInstall(raw, value)
      }
    }
  }

  public func definition() -> ModuleDefinition {
    Function("bridgeContractId") {
      String(cString: cem_bridge_contract_id())
    }

    Function("wireContractId") {
      String(cString: cem_wire_contract_id())
    }

    Function("storageBindingContractId") {
      String(cString: cem_storage_binding_contract_id())
    }

    // Diagnostics for the memory reports, outside the package's API: the process's physical
    // footprint now and at its peak, which is what the system's memory limit acts on.
    Function("memory") {
      try Self.memory()
    }

    // Diagnostics for the reconnect check, in the diagnostics build alone: while held, no socket
    // hands the replication client a frame, so its reader stops as it does behind a slow client.
    #if CONVEX_EMBEDDED_DIAGNOSTICS
    Function("hold") {
      Self.hold.close()
    }

    Function("release") {
      Self.hold.open()
    }
    #endif

    AsyncFunction("open") { (path: String, selectorKey: String, defaultIdentityKey: String) in
      let resolved = try Self.resolve(path)
      var error = CemBuffer(ptr: nil, len: 0, capacity: 0)
      let handle = resolved.withCString { pathPointer in
        selectorKey.withCString { selectorPointer in
          defaultIdentityKey.withCString { identityPointer in
            cem_open_path(pathPointer, selectorPointer, identityPointer, &error)
          }
        }
      }
      guard handle != 0 else {
        throw NativeStoreException(Self.consume(
          &error,
          fallback: "Rust storage rejected the database path or could not open it."
        ))
      }
      cem_buffer_free(error)
      return ConvexEmbeddedNativeStore(handle: handle, files: try Files.open())
    }

    AsyncFunction("delete") { (path: String) in
      let resolved = try Self.resolve(path)
      var failure = resolved.withCString { pathPointer in cem_delete_path(pathPointer) }
      guard failure.len == 0 else {
        throw NativeStoreException(Self.consume(
          &failure,
          fallback: "Rust storage could not delete the database."
        ))
      }
      cem_buffer_free(failure)
    }

    Class("Store", ConvexEmbeddedNativeStore.self) {
      Function("handle") { (store: ConvexEmbeddedNativeStore) in
        try store.openHandle()
      }
      // The replication client's socket, owned here so its frames reach the client with no
      // JavaScript between: each is read only once the client took the one before it.
      AsyncFunction("socketOpen") {
        (store: ConvexEmbeddedNativeStore, id: Int, url: String, headers: [String: String], promise: Promise) in
        store.sockets.open(id, url: url, headers: headers, frame: { text in
          #if CONVEX_EMBEDDED_DIAGNOSTICS
          Self.hold.pass()
          #endif
          guard let socket = UInt32(exactly: id) else {
            throw NativeStoreException("The websocket id \(id) is outside u32.")
          }
          return try store.frame(socket, text)
        }, promise: promise)
      }
      AsyncFunction("socketGone") { (store: ConvexEmbeddedNativeStore, id: Int, promise: Promise) in
        store.sockets.gone(id, promise: promise)
      }
      Function("socketSend") { (store: ConvexEmbeddedNativeStore, id: Int, message: String) in
        try store.sockets.send(id, message: message)
      }
      Function("socketClose") { (store: ConvexEmbeddedNativeStore, id: Int, code: Int, reason: String) in
        store.sockets.close(id, code: code, reason: reason)
      }
      Function("clockRead") { (store: ConvexEmbeddedNativeStore) in
        try store.clockRead()
      }
      AsyncFunction("exportFile") {
        (store: ConvexEmbeddedNativeStore, key: String, op: Int, size: Int, contentType: String?) in
        try store.exportFile(key, op: op, size: size, contentType: contentType)
      }.runOnQueue(Self.storeQueue)
      Function("releaseFile") { (store: ConvexEmbeddedNativeStore, url: String) in
        store.files.release(url)
      }
      AsyncFunction("importBlob") {
        (store: ConvexEmbeddedNativeStore, blobId: String, offset: Int, size: Int, op: Int, chunk: Int) in
        try store.importBlob(
          try self.blobs(), blobId: blobId, offset: offset, size: size, op: op, chunk: chunk
        )
      }.runOnQueue(Self.storeQueue)
      AsyncFunction("exportBlob") { (store: ConvexEmbeddedNativeStore, key: String, op: Int, size: Int) in
        try store.exportBlob(try self.blobs(), key: key, op: op, size: size)
      }.runOnQueue(Self.storeQueue)
      AsyncFunction("upload") {
        (store: ConvexEmbeddedNativeStore, uploadUrl: String, contentType: String?, op: Int, size: Int) in
        try store.upload(uploadUrl, contentType: contentType, op: op, size: size)
      }.runOnQueue(Self.storeQueue)
      AsyncFunction("download") { (store: ConvexEmbeddedNativeStore, url: String, op: Int, chunk: Int) in
        try store.download(url, op: op, chunk: chunk)
      }.runOnQueue(Self.storeQueue)
      Function("abortDownloads") { (store: ConvexEmbeddedNativeStore) in
        store.transfers.abortDownloads()
      }
      AsyncFunction("close") { (store: ConvexEmbeddedNativeStore) in
        try store.close()
      }.runOnQueue(Self.storeQueue)
    }
  }

  /// `task_info(TASK_VM_INFO)`: `phys_footprint` and `ledger_phys_footprint_peak`, in bytes.
  private static func memory() throws -> [String: Any] {
    var info = task_vm_info_data_t()
    var count = mach_msg_type_number_t(
      MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<integer_t>.size
    )
    let result = withUnsafeMutablePointer(to: &info) { pointer in
      pointer.withMemoryRebound(to: integer_t.self, capacity: Int(count)) { raw in
        task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), raw, &count)
      }
    }
    guard result == KERN_SUCCESS else {
      throw NativeStoreException("task_info(TASK_VM_INFO) failed: \(result)")
    }
    return [
      "measure": "phys_footprint",
      "current": Double(info.phys_footprint),
      "peak": Double(info.ledger_phys_footprint_peak),
    ]
  }

  /// React Native's blob module (`RCTBlobManager`), which holds the bytes of every `Blob`
  /// JavaScript sees. It is reached by name, as `expo/fetch` reaches it, since this pod links no
  /// React headers.
  private func blobs() throws -> NSObject {
    guard let blobs: NSObject = appContext?.nativeModule(named: "BlobModule") else {
      throw NativeStoreException("React Native's blob module is unavailable.")
    }
    return blobs
  }

  private static func resolve(_ input: String) throws -> String {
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
    try FileManager.default.createDirectory(
      at: url.deletingLastPathComponent(),
      withIntermediateDirectories: true
    )
    return url.path
  }

  fileprivate static func consume(_ buffer: inout CemBuffer, fallback: String) -> String {
    defer {
      cem_buffer_free(buffer)
      buffer = CemBuffer(ptr: nil, len: 0, capacity: 0)
    }
    guard buffer.len > 0, let pointer = buffer.ptr else { return fallback }
    return String(decoding: UnsafeBufferPointer(start: pointer, count: Int(buffer.len)), as: UTF8.self)
  }
}

public final class ConvexEmbeddedNativeStore: SharedObject {
  private let lock = NSLock()
  private var handle: UInt64?
  let files: Files
  let transfers = Transfers()
  let sockets = Sockets()

  init(handle: UInt64, files: Files) {
    self.handle = handle
    self.files = files
    super.init()
  }

  /// POSTs the `size` bytes the POST `op` sends to `uploadUrl`, read a chunk at a time as
  /// URLSession takes the body, and answers the response's status and body. Nothing but its
  /// answer ends it: the core keeps that answer across its replication client's end.
  func upload(_ uploadUrl: String, contentType: String?, op: Int, size: Int) throws -> [String: Any] {
    let handle = try openHandle()
    guard let url = URL(string: uploadUrl) else {
      throw NativeStoreException("The upload URL is invalid.")
    }
    var request = URLRequest(url: url)
    request.httpMethod = "POST"
    request.setValue(String(size), forHTTPHeaderField: "Content-Length")
    if let contentType { request.setValue(contentType, forHTTPHeaderField: "Content-Type") }
    guard let op = UInt32(exactly: op) else {
      throw NativeStoreException("The upload names no operation.")
    }
    let answer = try transfers.run(request, body: { index in
      try Self.chunk(handle, op: op, index: index)
    })
    return ["status": answer.status, "body": String(decoding: answer.body, as: UTF8.self)]
  }

  /// GETs `url` and appends its body to the stage the read `op` fills in pieces of exactly
  /// `chunk` bytes, the last one shorter, answering the response's status; a failure's body is
  /// not appended.
  func download(_ url: String, op: Int, chunk: Int) throws -> Int {
    let handle = try openHandle()
    guard let target = URL(string: url), let op = UInt32(exactly: op) else {
      throw NativeStoreException("The download URL is invalid.")
    }
    return try transfers.run(URLRequest(url: target), piece: max(chunk, 1), sink: { piece in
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
  func exportBlob(_ blobs: NSObject, key: String, op: Int, size: Int) throws -> [String: Any]? {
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
    return ["blobId": blobId, "size": data.length]
  }

  private static func chunk(_ handle: UInt64, op: UInt32, index: UInt32) throws -> Data? {
    var error = CemBuffer(ptr: nil, len: 0, capacity: 0)
    var start: UInt = 0
    let buffer = cem_transfer_chunk(handle, op, index, &start, &error)
    guard error.len == 0 else {
      cem_buffer_free(buffer)
      throw NativeStoreException(ConvexEmbeddedNativeModule.consume(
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
      throw NativeStoreException(ConvexEmbeddedNativeModule.consume(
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
      throw NativeStoreException(ConvexEmbeddedNativeModule.consume(
        &error,
        fallback: "Rust storage could not write the file out."
      ))
    }
    cem_buffer_free(error)
    return exported
  }

  /// Hands the replication driver one frame of `socket`, waiting until it took it on its credit;
  /// whether it still reads. Only a socket's own receive thread calls it.
  func frame(_ socket: UInt32, _ message: String) throws -> Bool {
    let handle = try openHandle()
    var error = CemBuffer(ptr: nil, len: 0, capacity: 0)
    var text = message
    let accepted = text.withUTF8 { bytes in
      cem_frame(handle, socket, bytes.baseAddress, UInt(bytes.count), &error)
    }
    guard error.len == 0 else {
      throw NativeStoreException(ConvexEmbeddedNativeModule.consume(
        &error,
        fallback: "Rust storage could not take the frame."
      ))
    }
    cem_buffer_free(error)
    return accepted
  }

  func clockRead() throws -> Double {
    var error = CemBuffer(ptr: nil, len: 0, capacity: 0)
    let value = cem_clock_read_value(try openHandle(), &error)
    guard value.isFinite else {
      throw NativeStoreException(ConvexEmbeddedNativeModule.consume(
        &error,
        fallback: "Rust storage clock is unavailable."
      ))
    }
    cem_buffer_free(error)
    return value
  }

  func close() throws {
    lock.lock()
    let current = handle
    handle = nil
    lock.unlock()
    guard let current else { return }
    transfers.abortDownloads()
    sockets.closeAll()
    files.clear()
    var error = cem_close(current)
    guard error.len == 0 else {
      throw NativeStoreException(ConvexEmbeddedNativeModule.consume(
        &error,
        fallback: "Rust storage could not close the database."
      ))
    }
    cem_buffer_free(error)
  }

  public override func sharedObjectDidRelease() {
    try? close()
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
/// nothing links or maps it; a process starts by removing what an earlier one left.
final class Files {
  private static let lock = NSLock()
  private static var swept = false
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

  static func open() throws -> Files {
    let root = try FileManager.default.url(
      for: .cachesDirectory,
      in: .userDomainMask,
      appropriateFor: nil,
      create: true
    ).appendingPathComponent("ConvexEmbedded/files", isDirectory: true)
    lock.lock()
    defer { lock.unlock() }
    if !swept {
      try? FileManager.default.removeItem(at: root)
      swept = true
    }
    return Files(directory: root.appendingPathComponent(UUID().uuidString, isDirectory: true))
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
  private var downloads: [ObjectIdentifier: URLSessionTask] = [:]

  /// Runs `request` to its end: an upload's body read from `body` a chunk at a time, a download's
  /// pieces handed to `sink` as they arrive. Answers the status and, without a sink, the body.
  func run(
    _ request: URLRequest,
    body: ((UInt32) throws -> Data?)? = nil,
    piece: Int = 0,
    sink: ((Data) throws -> Void)? = nil
  ) throws -> (status: Int, body: Data) {
    let transfer = Transfer(body: body, piece: piece, sink: sink)
    let queue = OperationQueue()
    queue.maxConcurrentOperationCount = 1
    let session = URLSession(configuration: .default, delegate: transfer, delegateQueue: queue)
    defer { session.finishTasksAndInvalidate() }
    let task = body == nil
      ? session.dataTask(with: request)
      : session.uploadTask(withStreamedRequest: request)
    let key = ObjectIdentifier(task)
    if body == nil {
      lock.lock()
      downloads[key] = task
      lock.unlock()
    }
    defer {
      lock.lock()
      downloads[key] = nil
      lock.unlock()
    }
    task.resume()
    return try transfer.wait()
  }

  /// Cancels every download in flight: the socket they rode beside went, or the store closed.
  func abortDownloads() {
    lock.lock()
    let tasks = Array(downloads.values)
    lock.unlock()
    for task in tasks { task.cancel() }
  }
}

/// One task's delegate: it hands URLSession a stream of the upload's chunks, sinks a download's
/// bytes in pieces of exactly `piece` bytes (the last one shorter), and signals once the task
/// ends.
private final class Transfer: NSObject, URLSessionDataDelegate {
  private let body: ((UInt32) throws -> Data?)?
  private let piece: Int
  private let sink: ((Data) throws -> Void)?
  private var pending = Data()
  private let done = DispatchSemaphore(value: 0)
  private var status = 0
  private var received = Data()
  private var failure: Error?

  init(body: ((UInt32) throws -> Data?)?, piece: Int, sink: ((Data) throws -> Void)?) {
    self.body = body
    self.piece = piece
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
    pending.append(data)
    do {
      // Each piece is sunk from where the last one ended; what is left is moved to the front
      // once a callback, so every byte is copied a bounded number of times.
      let start = pending.startIndex
      var consumed = 0
      while pending.count - consumed >= piece {
        try sink(pending.subdata(in: start + consumed..<start + consumed + piece))
        consumed += piece
      }
      if consumed > 0 {
        pending.removeSubrange(start..<start + consumed)
        consumed = 0
      }
    } catch {
      failure = error
      dataTask.cancel()
    }
  }

  func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
    if failure == nil, let error { failure = error }
    if failure == nil, let sink, !pending.isEmpty, (200..<300).contains(status) {
      do {
        try sink(pending)
      } catch {
        failure = error
      }
    }
    pending = Data()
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
    frame: @escaping (String) throws -> Bool,
    promise: Promise
  ) {
    guard let target = URL(string: url) else {
      return promise.reject(NativeStoreException("The websocket URL is invalid."))
    }
    var request = URLRequest(url: target)
    for (name, value) in headers { request.setValue(value, forHTTPHeaderField: name) }
    let socket = Socket(request: request, frame: frame)
    socket.ended = { [weak self, weak socket] in
      guard let self, let socket else { return }
      self.forget(id, socket)
    }
    lock.lock()
    sockets[id] = socket
    lock.unlock()
    socket.start(promise)
  }

  func gone(_ id: Int, promise: Promise) {
    guard let socket = find(id) else { return promise.resolve("websocket closed") }
    socket.whenGone(promise)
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
  private static let actorEnded = "the replication actor ended"
  private let lock = NSLock()
  private let frame: (String) throws -> Bool
  private var session: URLSession!
  private var task: URLSessionWebSocketTask!
  private var opened: Promise?
  private var reason: String?
  private var waiting: Promise?
  var ended: (() -> Void)?

  init(request: URLRequest, frame: @escaping (String) throws -> Bool) {
    self.frame = frame
    super.init()
    // A queue of its own: its receive handler blocks until the client takes each frame.
    let queue = OperationQueue()
    queue.maxConcurrentOperationCount = 1
    session = URLSession(configuration: .default, delegate: self, delegateQueue: queue)
    task = session.webSocketTask(with: request)
    // A frame is as large as the deployment makes it (a transition chunk is at most 5 MB of
    // JSON, and an unsplit transition is bounded by its own size); only one is held at a time.
    task.maximumMessageSize = Int.max
  }

  func start(_ promise: Promise) {
    lock.lock()
    opened = promise
    lock.unlock()
    task.resume()
  }

  func urlSession(
    _ session: URLSession,
    webSocketTask: URLSessionWebSocketTask,
    didOpenWithProtocol protocol: String?
  ) {
    lock.lock()
    let promise = opened
    opened = nil
    lock.unlock()
    promise?.resolve()
    receive()
  }

  func urlSession(
    _ session: URLSession,
    webSocketTask: URLSessionWebSocketTask,
    didCloseWith closeCode: URLSessionWebSocketTask.CloseCode,
    reason: Data?
  ) {
    let text = reason.flatMap { String(data: $0, encoding: .utf8) } ?? ""
    finish(text.isEmpty ? "websocket closed with code \(closeCode.rawValue)" : text)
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
          if try self.frame(text) {
            self.receive()
          } else {
            self.close(code: 1000, reason: Socket.actorEnded)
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
      if let error { self?.finish("websocket error: \(error.localizedDescription)") }
    }
  }

  func close(code: Int, reason: String) {
    let closeCode = URLSessionWebSocketTask.CloseCode(rawValue: code) ?? .normalClosure
    task.cancel(with: closeCode, reason: reason.data(using: .utf8))
    finish(reason.isEmpty ? "websocket closed with code \(code)" : reason)
  }

  func whenGone(_ promise: Promise) {
    lock.lock()
    if let reason {
      lock.unlock()
      return promise.resolve(reason)
    }
    waiting = promise
    lock.unlock()
  }

  /// Ends the socket once, with `text`: a connect still pending fails with it, and the host
  /// waiting on the socket's end hears it.
  private func finish(_ text: String) {
    lock.lock()
    guard reason == nil else { return lock.unlock() }
    reason = text
    let pending = opened
    let gone = waiting
    opened = nil
    waiting = nil
    lock.unlock()
    pending?.reject(NativeStoreException(text))
    gone?.resolve(text)
    ended?()
    ended = nil
    session.finishTasksAndInvalidate()
  }
}

private final class NativeStoreException: GenericException<String>, @unchecked Sendable {
  override var reason: String { param }
}

