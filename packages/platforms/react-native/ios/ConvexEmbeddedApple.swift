import ConvexEmbeddedHost
import Dispatch
import Foundation
import UniformTypeIdentifiers

/// What the platform performs for the C++ TurboModule (`cpp/ConvexEmbeddedPlatform.h`): each
/// store's effects through the Swift library's `Platform`, as the library's own stores perform
/// theirs, and the ends only React Native has: the key read before the open, files and React
/// Native's blob module, over the store the library opened under each handle. Every completion is
/// called exactly once, from whichever queue finished.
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

  /// The key of the store at `store`, read from its slot in `group`, or drawn and filled there,
  /// before the library reads any byte of the store (docs/spec/storage/cipher.md, Key). The key is
  /// lent to `done` for the call, then wiped; a refusal is the typed failure record the open
  /// rejects with.
  @objc public func key(_ store: String, group: String?, done: @escaping (String?, NSMutableData?) -> Void) {
    Self.storeQueue.async {
      do {
        let key = try Platform.key(store, group: group)
        let lent = NSMutableData(bytes: key, length: key.count)
        Slot.wipe(key)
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

  /// The store `handle` opened at `store`, its slots in `group`: the library's platform performs
  /// its effects from here on.
  @objc public func opened(_ handle: UInt64, store: String, group: String?) throws {
    let opened = Store(handle: handle, files: Files.open(try files.get()), group: group, path: store)
    lock.lock()
    stores[handle] = opened
    lock.unlock()
    opened.watch()
  }

  /// The effects of a turn of the store `handle` that the platform performs, lent for the call;
  /// throws where they do not read as a turn's, which ends the store. A store already closing
  /// performs nothing.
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

  /// Removes the key's slot `name` of the store at `store` in the access group `group` when one is
  /// given, for a reset of the store; an absent slot is empty already.
  @objc public func slotClear(
    _ store: String, name: String, group: String?, done: @escaping (String?) -> Void
  ) {
    Self.storeQueue.async {
      do {
        try Slot(group: group, store: store).empty(name)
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

/// One store the library opened under `handle`: the Swift library's `Platform` performs the
/// effects its core asks of iOS on the store's own queue, and `Files` holds what `getUrl` and a
/// read's Blob handed out.
final class Store: Owner {
  let queue = DispatchQueue(label: "dev.convex.embedded.platform", qos: .userInitiated)
  let files: Files
  private let lock = NSLock()
  private let open: Core
  private var closed = false
  private let group: String?
  private let path: String
  private lazy var platform = Platform(owner: self, group: group, store: path)

  init(handle: UInt64, files: Files, group: String?, path: String) {
    self.open = Core(handle: handle)
    self.files = files
    self.group = group
    self.path = path
  }

  /// The core until the store closes.
  var core: Core? {
    lock.lock()
    defer { lock.unlock() }
    return closed ? nil : open
  }

  func give(_ input: Wire.CoreInput) {
    _ = try? core?.give([input])
  }

  /// Hands the replication client the device's reachability until `release`.
  func watch() {
    run { self.platform.watch() }
  }

  /// Starts each effect of `reply`, the turn's effects the platform performs, in order; a reply
  /// that carried a seed is wiped once read (docs/spec/sync/keys.yaml, Slot).
  func perform(_ reply: [UInt8]) throws {
    let effects = try Platform.effects(reply)
    if effects.contains(where: { if case .fill = $0 { true } else { false } }) { Slot.wipe(reply) }
    run { for effect in effects { self.platform.perform(effect) } }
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

  /// Ends what the platform holds for the store; the library closes the store itself.
  func release() {
    lock.lock()
    let was = closed
    closed = true
    lock.unlock()
    guard !was else { return }
    run { self.platform.close() }
    files.clear()
  }

  func openHandle() throws -> UInt64 {
    guard let core else { throw NativeStoreException("Native store is closed.") }
    return core.handle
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

