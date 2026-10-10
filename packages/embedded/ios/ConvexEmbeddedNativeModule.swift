import ExpoModulesCore
import Dispatch
import Foundation
import UniformTypeIdentifiers
import ConvexEmbeddedMobile

public final class ConvexEmbeddedNativeModule: Module {
  // `remoteNext` intentionally blocks until the Rust actor commits work or closes. Expo's default
  // AsyncFunction queue is serial, so every store call must use a concurrent queue or that wait
  // would prevent identity, pull, auth, and close calls from ever reaching Rust.
  private static let storeQueue = DispatchQueue(
    label: "dev.convex.embedded.store",
    qos: .userInitiated,
    attributes: .concurrent
  )

  public func definition() -> ModuleDefinition {
    Name("ConvexEmbeddedNative")

    Function("bridgeContractId") {
      String(cString: cem_bridge_contract_id())
    }

    Function("wireContractId") {
      String(cString: cem_wire_contract_id())
    }

    Function("storageBindingContractId") {
      String(cString: cem_storage_binding_contract_id())
    }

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
      AsyncFunction("call") { (store: ConvexEmbeddedNativeStore, request: Data) in
        try store.call(request)
      }.runOnQueue(Self.storeQueue)
      // A sync-mode call: the library answers it on this thread under the store's lock.
      Function("callSync") { (store: ConvexEmbeddedNativeStore, request: Data) in
        try store.call(request)
      }
      Function("clockRead") { (store: ConvexEmbeddedNativeStore) in
        try store.clockRead()
      }
      AsyncFunction("exportFile") { (store: ConvexEmbeddedNativeStore, key: String, contentType: String?) in
        try store.exportFile(key, contentType: contentType)
      }.runOnQueue(Self.storeQueue)
      Function("releaseFile") { (store: ConvexEmbeddedNativeStore, url: String) in
        store.files.release(url)
      }
      AsyncFunction("close") { (store: ConvexEmbeddedNativeStore) in
        try store.close()
      }.runOnQueue(Self.storeQueue)
    }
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

  init(handle: UInt64, files: Files) {
    self.handle = handle
    self.files = files
    super.init()
  }

  /// A `file://` URL of the file `key` names, or nil when the store holds no bytes for it.
  func exportFile(_ key: String, contentType: String?) throws -> String? {
    let handle = try openHandle()
    let file = try files.next(contentType: contentType)
    var error = CemBuffer(ptr: nil, len: 0, capacity: 0)
    let exported = key.withCString { keyPointer in
      file.path.withCString { pathPointer in
        cem_export_file(handle, keyPointer, pathPointer, &error)
      }
    }
    guard error.len == 0 else {
      throw NativeStoreException(ConvexEmbeddedNativeModule.consume(
        &error,
        fallback: "Rust storage could not write the file out."
      ))
    }
    cem_buffer_free(error)
    return exported ? file.absoluteString : nil
  }

  func call(_ request: Data) throws -> Data {
    let handle = try openHandle()
    let buffer = request.withUnsafeBytes { raw in
      cem_request(handle, raw.bindMemory(to: UInt8.self).baseAddress, UInt(raw.count))
    }
    guard buffer.len > 0, let pointer = buffer.ptr else {
      cem_buffer_free(buffer)
      guard buffer.len == 0 else {
        throw NativeStoreException("Rust storage returned an invalid response buffer.")
      }
      return Data()
    }
    // The reply is handed to JavaScript in place; Rust frees it when the Data is released.
    return Data(
      bytesNoCopy: pointer,
      count: Int(buffer.len),
      deallocator: .custom { _, _ in cem_buffer_free(buffer) }
    )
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

  private func openHandle() throws -> UInt64 {
    lock.lock()
    defer { lock.unlock() }
    guard let handle else { throw NativeStoreException("Native store is closed.") }
    return handle
  }
}

/// The files `getUrl` handed out for one store, in a cache directory of its own. Each lives until
/// the runtime releases its URL (no watch names it, its file was deleted, or the partition moved)
/// or the store closes; a process starts by removing what an earlier one left.
final class Files {
  private static let lock = NSLock()
  private static var swept = false
  private let directory: URL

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

  func next(contentType: String?) throws -> URL {
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    let file = directory.appendingPathComponent(UUID().uuidString, isDirectory: false)
    guard
      let contentType,
      let type = UTType(mimeType: contentType),
      let fileExtension = type.preferredFilenameExtension
    else { return file }
    return file.appendingPathExtension(fileExtension)
  }

  func release(_ url: String) {
    guard
      let file = URL(string: url), file.isFileURL,
      file.deletingLastPathComponent().standardizedFileURL == directory.standardizedFileURL
    else { return }
    try? FileManager.default.removeItem(at: file)
  }

  func clear() {
    try? FileManager.default.removeItem(at: directory)
  }
}

private final class NativeStoreException: GenericException<String> {
  override var reason: String { param }
}
