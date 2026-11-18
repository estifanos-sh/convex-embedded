import Foundation
import Security

/// The Apple host's secret slot (docs/spec/sync/keys.yaml, Slot): one Keychain item a principal,
/// a generic password under this package's service and the slot's name, readable after the
/// device's first unlock, never synchronized and never migrated to another device. A slot that
/// holds a seed is never written again: its fill is refused as a duplicate. Forensic tools read an
/// item in the after-first-unlock state; that is the protection, no more.
struct Slot {
  private static let service = "dev.convex.embedded.slot"

  /// What the slot `name` holds, nil when it is empty.
  func read(_ name: String) throws -> [UInt8]? {
    let query: [CFString: Any] = [
      kSecClass: kSecClassGenericPassword,
      kSecAttrService: Self.service,
      kSecAttrAccount: name,
      kSecReturnData: true,
      kSecMatchLimit: kSecMatchLimitOne,
    ]
    var item: CFTypeRef?
    let status = SecItemCopyMatching(query as CFDictionary, &item)
    if status == errSecItemNotFound { return nil }
    guard status == errSecSuccess, let data = item as? Data else { throw Refused(status: status) }
    return [UInt8](data)
  }

  /// Writes `secret` to the empty slot `name`.
  func fill(_ name: String, _ secret: [UInt8]) throws {
    let item: [CFString: Any] = [
      kSecClass: kSecClassGenericPassword,
      kSecAttrService: Self.service,
      kSecAttrAccount: name,
      kSecAttrAccessible: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
      kSecAttrSynchronizable: false,
      kSecValueData: Data(secret),
    ]
    let status = SecItemAdd(item as CFDictionary, nil)
    guard status == errSecSuccess else { throw Refused(status: status) }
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
