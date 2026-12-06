import Foundation
import Security

/// The Apple host's secret slot (docs/spec/sync/keys.yaml, Slot): one Keychain item a principal,
/// a generic password under this package's service and the slot's name, readable after the
/// device's first unlock, never synchronized and never migrated to another device. A slot that
/// holds a seed is never written again: its fill is refused as a duplicate. Only
/// `errSecItemNotFound` reads a slot empty: every other answer, `errSecInteractionNotAllowed` before
/// the first unlock among them, is thrown. Forensic tools read an item in the after-first-unlock
/// state; that is the protection, no more. A `group` names the Keychain access group every query
/// and add is made in, so an app extension sharing the store reads the app's items; the Keychain
/// answers `errSecMissingEntitlement` for a group the entitlements do not grant, which is thrown,
/// never read as empty. A `synced` slot, the `recovery` slot alone, is a synchronizable item
/// instead, which iCloud Keychain carries end to end encrypted to the user's other devices, so a
/// new device finds it; it is readable after the first unlock, as a synchronizable item cannot be
/// this device's only (docs/spec/sync/keys.yaml, Slot, Recovery).
struct Slot {
  private static let service = "dev.convex.embedded.slot"
  let group: String?
  let synced: Bool

  init(group: String? = nil, synced: Bool = false) {
    self.group = group
    self.synced = synced
  }

  private var grouped: [CFString: Any] {
    (group.map { [kSecAttrAccessGroup: $0] } ?? [:]).merging([kSecAttrSynchronizable: synced]) { $1 }
  }

  /// What the slot `name` holds, nil when it is empty: copied out of the Keychain's answer, whose
  /// own buffer is the Security framework's to free.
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

  /// Writes `secret` to the empty slot `name`, through a buffer of the Keychain's value that is
  /// wiped once it answered.
  func fill(_ name: String, _ secret: [UInt8]) throws {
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

  /// Removes the slot `name`, as a reset of its store or the core's `empty` asks; an absent slot is
  /// empty already.
  func empty(_ name: String) throws {
    let query: [CFString: Any] = [
      kSecClass: kSecClassGenericPassword,
      kSecAttrService: Self.service,
      kSecAttrAccount: name,
    ].merging(grouped) { $1 }
    let status = SecItemDelete(query as CFDictionary)
    guard status == errSecSuccess || status == errSecItemNotFound else { throw Refused(status: status) }
  }

  /// Zeroes `secret` where its bytes lie, so every copy sharing its storage is wiped with it
  /// rather than a copy of its own that a write through the array would make.
  static func wipe(_ secret: [UInt8]) {
    secret.withUnsafeBufferPointer { bytes in
      guard let base = bytes.baseAddress else { return }
      _ = memset_s(UnsafeMutableRawPointer(mutating: base), bytes.count, 0, bytes.count)
    }
  }

  /// What the Keychain answered, as its status's words.
  struct Refused: Error, CustomStringConvertible {
    let status: OSStatus

    var description: String {
      let words = SecCopyErrorMessageString(status, nil).map { $0 as String } ?? "OSStatus \(status)"
      return "the Keychain refused the slot: \(words)"
    }
  }
}
