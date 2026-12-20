import Foundation
import Security

/// docs/spec/sync/keys.yaml, Slot, Recovery; docs/spec/runtime/swift.yaml, Keychain
struct Slot {
  private static let service = "dev.convex.embedded.slot"
  let group: String?
  let synced: Bool
  let store: String?

  init(group: String? = nil, synced: Bool = false, store: String? = nil) {
    self.group = group
    self.synced = synced
    self.store = store
  }

  private var grouped: [CFString: Any] {
    (group.map { [kSecAttrAccessGroup: $0] } ?? [:]).merging([kSecAttrSynchronizable: synced]) { $1 }
  }

  /// docs/spec/runtime/swift.yaml, Keychain
  func read(_ name: String) throws -> [UInt8]? {
    let query: [CFString: Any] = [
      kSecClass: kSecClassGenericPassword,
      kSecAttrService: Self.service,
      kSecAttrAccount: name,
      kSecReturnData: true,
      kSecMatchLimit: kSecMatchLimitOne,
    ].merging(grouped) { $1 }
    var item: CFTypeRef?
    let status = SecItemCopyMatching(query as CFDictionary, &item)
    if status == errSecItemNotFound { return nil }
    guard status == errSecSuccess, let item, CFGetTypeID(item) == CFDataGetTypeID() else {
      throw Refused(status: status)
    }
    let data = unsafeDowncast(item, to: CFData.self)
    let count = CFDataGetLength(data)
    var secret = [UInt8](repeating: 0, count: count)
    CFDataGetBytes(data, CFRange(location: 0, length: count), &secret)
    return secret
  }

  /// docs/spec/sync/keys.yaml, Slot
  func device(_ name: String, count: UInt32) throws -> [UInt8]? {
    guard let seed = try read(name) else { return nil }
    if let marked = try marked(name), marked <= count { return seed }
    Self.wipe(seed)
    try empty(name)
    return nil
  }

  /// docs/spec/runtime/swift.yaml, Keychain
  func fill(_ name: String, _ secret: [UInt8], count: UInt32? = nil) throws {
    if let count { try mark(name, count) }
    guard let value = CFDataCreateMutable(nil, secret.count) else { throw Refused(status: errSecAllocate) }
    CFDataAppendBytes(value, secret, secret.count)
    defer { _ = memset_s(CFDataGetMutableBytePtr(value), secret.count, 0, secret.count) }
    let item: [CFString: Any] = [
      kSecClass: kSecClassGenericPassword,
      kSecAttrService: Self.service,
      kSecAttrAccount: name,
      kSecAttrAccessible: synced
        ? kSecAttrAccessibleAfterFirstUnlock : kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
      kSecValueData: value,
    ].merging(grouped) { $1 }
    let status = SecItemAdd(item as CFDictionary, nil)
    guard status == errSecSuccess else { throw Refused(status: status) }
  }

  /// docs/spec/runtime/swift.yaml, Keychain
  func empty(_ name: String) throws {
    let query: [CFString: Any] = [
      kSecClass: kSecClassGenericPassword,
      kSecAttrService: Self.service,
      kSecAttrAccount: name,
    ].merging(grouped) { $1 }
    let status = SecItemDelete(query as CFDictionary)
    guard status == errSecSuccess || status == errSecItemNotFound else { throw Refused(status: status) }
    guard let marker = marker(name) else { return }
    guard unlink(marker.path) == 0 || errno == ENOENT else { throw Unmarked(errno: errno) }
  }

  /// docs/spec/storage/durability.md, Marker
  func mark(_ name: String, _ count: UInt32) throws {
    guard let marker = marker(name) else { return }
    let bytes = withUnsafeBytes(of: count.littleEndian) { Array($0) }
    let file = open(marker.path, O_WRONLY)
    if file < 0, errno == ENOENT { return try create(marker, bytes) }
    guard file >= 0 else { throw Unmarked(errno: errno) }
    let wrote = pwrite(file, bytes, bytes.count, 0)
    let synced = fcntl(file, F_FULLFSYNC)
    let failed = errno
    close(file)
    guard wrote == bytes.count, synced != -1 else { throw Unmarked(errno: failed) }
  }

  /// docs/spec/storage/durability.md, Marker
  private func create(_ marker: URL, _ bytes: [UInt8]) throws {
    var apart = URL(fileURLWithPath: marker.path + ".apart")
    let file = open(apart.path, O_WRONLY | O_CREAT | O_TRUNC, 0o600)
    guard file >= 0 else { throw Unmarked(errno: errno) }
    let wrote = write(file, bytes, bytes.count)
    let synced = fcntl(file, F_FULLFSYNC)
    let failed = errno
    close(file)
    guard wrote == bytes.count, synced != -1 else { throw Unmarked(errno: failed) }
    var excluded = URLResourceValues()
    excluded.isExcludedFromBackup = true
    try apart.setResourceValues(excluded)
    guard rename(apart.path, marker.path) == 0 else { throw Unmarked(errno: errno) }
    let directory = open(marker.deletingLastPathComponent().path, O_RDONLY)
    guard directory >= 0 else { throw Unmarked(errno: errno) }
    defer { close(directory) }
    guard fcntl(directory, F_FULLFSYNC) != -1 else { throw Unmarked(errno: errno) }
  }

  private func marked(_ name: String) throws -> UInt32? {
    guard let marker = marker(name) else { return nil }
    let file = open(marker.path, O_RDONLY)
    if file < 0, errno == ENOENT { return nil }
    guard file >= 0 else { throw Unmarked(errno: errno) }
    defer { close(file) }
    var bytes = [UInt8](repeating: 0, count: 5)
    let read = Darwin.read(file, &bytes, bytes.count)
    guard read == 4 else { throw Unmarked(errno: read < 0 ? errno : EIO) }
    return UInt32(bytes[0]) | UInt32(bytes[1]) << 8 | UInt32(bytes[2]) << 16 | UInt32(bytes[3]) << 24
  }

  private func marker(_ name: String) -> URL? {
    guard !synced, let store else { return nil }
    return URL(fileURLWithPath: "\(store)-marker-\(name)")
  }

  /// docs/spec/runtime/swift.yaml, Keychain
  static func wipe(_ secret: [UInt8]) {
    secret.withUnsafeBufferPointer { bytes in
      guard let base = bytes.baseAddress else { return }
      _ = memset_s(UnsafeMutableRawPointer(mutating: base), bytes.count, 0, bytes.count)
    }
  }

  struct Unmarked: Error, CustomStringConvertible {
    let errno: Int32

    var description: String { "the slot's marker failed: \(String(cString: strerror(errno)))" }
  }

  /// docs/spec/runtime/swift.yaml, Keychain
  struct Refused: Error, CustomStringConvertible {
    let status: OSStatus

    var description: String {
      let words = SecCopyErrorMessageString(status, nil).map { $0 as String } ?? "OSStatus \(status)"
      return "the Keychain refused the slot: \(words)"
    }
  }
}
