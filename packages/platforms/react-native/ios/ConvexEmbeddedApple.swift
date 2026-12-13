import ConvexEmbeddedHost
import Dispatch
import Foundation
import UniformTypeIdentifiers

/// docs/spec/runtime/native.yaml, Platform, Once
@objc(ConvexEmbeddedApple)
public final class ConvexEmbeddedApple: NSObject {
  private static let storeQueue = DispatchQueue(
    label: "dev.convex.embedded.store",
    qos: .userInitiated,
    attributes: .concurrent
  )

  private let lock = NSLock()
  private var stores: [UInt64: Store] = [:]
  private let blobs: () -> NSObject?
  private let files = Result { try Files.sweep() }

  /// docs/spec/runtime/native.yaml, Provider
  @objc public init(blobs: @escaping () -> NSObject?) {
    self.blobs = blobs
    super.init()
  }

  @objc public func resolve(_ input: String) throws -> String {
    let url: URL
    if input.hasPrefix("/") {
      url = URL(fileURLWithPath: input)
    } else {
      url = try Self.directory().appendingPathComponent(input, isDirectory: false)
    }
    let directory = url.deletingLastPathComponent()
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    return url.path
  }

  /// docs/spec/runtime/host.yaml, Selected
  private static func directory() throws -> URL {
    try FileManager.default.url(
      for: .applicationSupportDirectory,
      in: .userDomainMask,
      appropriateFor: nil,
      create: true
    ).appendingPathComponent("ConvexEmbedded", isDirectory: true)
  }

  /// docs/spec/runtime/native.yaml, Origin
  @objc public func resources() throws -> String {
    guard let path = Bundle.main.resourcePath else {
      throw NativeStoreException("The application bundle has no resources.")
    }
    return path
  }

  /// docs/spec/storage/cipher.md, Key; docs/spec/sync/keys.yaml, Slot; docs/spec/runtime/native.yaml, Failure
  @objc public func key(_ store: String, group: String?, done: @escaping (String?, NSMutableData?) -> Void) {
    Self.storeQueue.async {
      do {
        let name = EmbeddedStore.named(URL(fileURLWithPath: store), in: try Self.directory())
        let key = try Platform.key(name, group: group)
        let lent = NSMutableData(bytes: key, length: key.count)
        Slot.wipe(key)
        done(nil, lent)
        lent.resetBytes(in: NSRange(location: 0, length: lent.length))
      } catch {
        done(Self.refused(error), nil)
      }
    }
  }

  /// docs/spec/runtime/native.yaml, Failure
  private static func refused(_ error: Error) -> String {
    let entitled = (error as? Slot.Refused)?.status != errSecMissingEntitlement
    return failed(
      entitled ? "EMBEDDED_STORAGE" : "EMBEDDED_INVALID_ARGUMENT", String(describing: error))
  }

  /// docs/spec/runtime/native.yaml, Failure
  private static func failed(_ code: String, _ message: String) -> String {
    message.withCString { messagePointer in
      code.withCString { codePointer in
        var record = cem_failure(codePointer, messagePointer)
        return consume(&record, fallback: message)
      }
    }
  }

  /// docs/spec/runtime/native.yaml, Platform
  @objc public func opened(_ handle: UInt64, store: String, group: String?) throws {
    let opened = Store(handle: handle, files: Files.open(try files.get()), group: group, path: store)
    lock.lock()
    stores[handle] = opened
    lock.unlock()
    opened.watch()
  }

  /// docs/spec/runtime/native.yaml, Turn, Closed
  @objc public func perform(_ handle: UInt64, effects: NSData) throws {
    try (try? find(handle))?.perform(
      [UInt8](UnsafeRawBufferPointer(start: effects.bytes, count: effects.length)))
  }

  @objc public func closing(_ handle: UInt64) {
    lock.lock()
    let store = stores.removeValue(forKey: handle)
    lock.unlock()
    store?.release()
  }

  @objc public func exportFile(
    _ handle: UInt64, key: String, op: Int, size: Int, contentType: String?,
    done: @escaping (String?, String?) -> Void
  ) {
    Self.storeQueue.async {
      do {
        done(nil, try self.find(handle).exportFile(key, op: op, size: size, contentType: contentType))
      } catch {
        done(Self.failure(error), nil)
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
        done(Self.failure(error))
      }
    }
  }

  /// docs/spec/runtime/native.yaml, Exported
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
        done(Self.failure(error), nil, 0)
      }
    }
  }

  /// docs/spec/runtime/native.yaml, Cleared
  @objc public func slotClear(
    _ store: String, name: String, group: String?, done: @escaping (String?) -> Void
  ) {
    Self.storeQueue.async {
      do {
        try Slot(group: group, store: store).empty(name)
        done(nil)
      } catch {
        done(Self.failed("EMBEDDED_STORAGE", String(describing: error)))
      }
    }
  }

  #if CONVEX_EMBEDDED_DIAGNOSTICS
  /// docs/spec/runtime/native.yaml, Memory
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

  #endif

  private func find(_ handle: UInt64) throws -> Store {
    lock.lock()
    defer { lock.unlock() }
    guard let store = stores[handle] else { throw NativeStoreException("Native store is closed.") }
    return store
  }

  /// docs/spec/runtime/native.yaml, Failure
  private static func failure(_ error: Error) -> String {
    if let failure = error as? NativeStoreException, failure.bridged { return failure.reason }
    return failed("EMBEDDED_RUNTIME", text(error))
  }

  private static func text(_ error: Error) -> String {
    (error as? NativeStoreException)?.reason ?? error.localizedDescription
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
  let bridged: Bool

  init(_ reason: String, bridged: Bool = false) {
    self.reason = reason
    self.bridged = bridged
  }
}

/// docs/spec/runtime/native.yaml, Platform, Exported
final class Store: Owner {
  let queue = DispatchQueue(label: "dev.convex.embedded.platform", qos: .userInitiated)
  let files: Files
  private let lock = NSLock()
  /// docs/spec/runtime/native.yaml, Closed
  private var state: State
  private let group: String?
  private let path: String
  private lazy var platform = Platform(owner: self, group: group, store: path)

  /// docs/spec/runtime/native.yaml, Closed
  private enum State {
    case open(Core)
    case closed
  }

  init(handle: UInt64, files: Files, group: String?, path: String) {
    self.state = .open(Core(handle: handle))
    self.files = files
    self.group = group
    self.path = path
  }

  /// docs/spec/runtime/native.yaml, Closed
  var core: Core? {
    lock.lock()
    defer { lock.unlock() }
    if case .open(let core) = state { return core }
    return nil
  }

  func give(_ input: Wire.CoreInput) {
    _ = try? core?.give([input])
  }

  /// docs/spec/runtime/native.yaml, Platform
  func watch() {
    run { self.platform.watch() }
  }

  /// docs/spec/sync/keys.yaml, Slot; docs/spec/runtime/native.yaml, Turn
  func perform(_ reply: [UInt8]) throws {
    let effects = try Platform.effects(reply)
    if effects.contains(where: { if case .fill = $0 { true } else { false } }) { Slot.wipe(reply) }
    run { for effect in effects { self.platform.perform(effect) } }
  }

  /// docs/spec/runtime/native.yaml, Blobs
  func importBlob(_ blobs: NSObject, blobId: String, offset: Int, size: Int, op: Int, chunk: Int) throws {
    let handle = try openHandle()
    guard let op = UInt32(exactly: op) else {
      throw NativeStoreException("The transfer is invalid.")
    }
    let resolve = NSSelectorFromString("resolve:")
    guard blobs.responds(to: resolve) else {
      throw NativeStoreException("React Native's blob module cannot resolve a Blob.")
    }
    // docs/spec/runtime/native.yaml, Blobs
    let queue = NSSelectorFromString("methodQueue")
    if blobs.responds(to: queue),
      let methods = blobs.perform(queue)?.takeUnretainedValue() as? DispatchQueue
    {
      methods.sync {}
    }
    // docs/spec/runtime/native.yaml, Blobs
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

  /// docs/spec/runtime/native.yaml, Exported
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

  private static func transfer(_ handle: UInt64, op: UInt32, piece: UnsafeRawBufferPointer) throws {
    var failure = cem_transfer_append(
      handle, op, piece.bindMemory(to: UInt8.self).baseAddress, UInt(piece.count)
    )
    guard failure.len == 0 else {
      let bridged = failure.ptr != nil
      throw NativeStoreException(
        consume(&failure, fallback: "Rust storage could not append the download."),
        bridged: bridged
      )
    }
    cem_buffer_free(failure)
  }

  /// docs/spec/runtime/native.yaml, Exported
  func exportFile(_ key: String, op: Int, size: Int, contentType: String?) throws -> String? {
    let handle = try openHandle()
    guard let op = UInt32(exactly: op), let size = UInt64(exactly: size) else {
      throw NativeStoreException("The transfer is invalid.")
    }
    return try files.link(key, contentType: contentType, write: { path in
      try Self.export(handle, op: op, size: size, path: path)
    })?.absoluteString
  }

  /// docs/spec/runtime/native.yaml, Exported
  private static func export(_ handle: UInt64, op: UInt32, size: UInt64, path: String) throws -> Bool {
    var error = CemBuffer(ptr: nil, len: 0, capacity: 0)
    let exported = path.withCString { pathPointer in
      cem_export_file(handle, op, size, pathPointer, &error)
    }
    guard error.len == 0 else {
      let bridged = error.ptr != nil
      throw NativeStoreException(
        consume(&error, fallback: "Rust storage could not write the file out."),
        bridged: bridged
      )
    }
    cem_buffer_free(error)
    return exported
  }

  /// docs/spec/runtime/native.yaml, Closed
  func release() {
    lock.lock()
    let open = state
    state = .closed
    lock.unlock()
    guard case .open = open else { return }
    run { self.platform.close() }
    files.clear()
  }

  func openHandle() throws -> UInt64 {
    guard let core else { throw NativeStoreException("Native store is closed.") }
    return core.handle
  }
}

/// docs/spec/runtime/native.yaml, Exported
final class Files {
  private let directory: URL
  private let lock = NSLock()
  /// docs/spec/runtime/native.yaml, Exported
  private var exports: [String: Export] = [:]
  private var links: [String: String] = [:]

  /// docs/spec/runtime/native.yaml, Exported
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

  /// docs/spec/runtime/native.yaml, Exported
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

  /// docs/spec/runtime/native.yaml, Exported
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

  /// docs/spec/runtime/native.yaml, Exported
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

  /// docs/spec/runtime/native.yaml, Exported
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

  /// docs/spec/runtime/native.yaml, Exported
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

