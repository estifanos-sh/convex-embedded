import CryptoKit
import Foundation

/// A device's or person's mark, as `demos/notes/lib/mark.ts` derives it: a hue and rings of arcs
/// from SHA-256 of its key, identical on every platform so the approval step can compare them. A
/// device's key is its `keys.devices` `device` (64 hex digits) or the same key read from a request
/// text (docs/spec/sync/keys.yaml, Texts: 103 Crockford symbols, the spare bits `000`, then the
/// key); a person's is their user id's UTF-8.
struct MarkShape: Equatable {
  /// One arc of a ring, in degrees: 0 is +x, clockwise. A start is not wrapped at 360.
  struct Arc: Equatable {
    let start: Double
    let sweep: Double
  }

  /// The geometry in a 100x100 box. Ring `k` draws at opacity `1 - 0.18 * k`; the small mark is
  /// for under 30pt.
  struct Geometry {
    let radii: [Double]
    let stroke: Double
    let gap: Double
    let dot: Double

    static let large = Geometry(radii: [42, 30, 18], stroke: 7.5, gap: 22, dot: 6)
    static let small = Geometry(radii: [40, 22], stroke: 11, gap: 34, dot: 7)
  }

  enum Subject {
    case device, person

    var domain: String {
      switch self {
      case .device: "convex-embedded-notes/mark\0"
      case .person: "convex-embedded-notes/person\0"
      }
    }
  }

  /// An index into `Theme.deviceHues`.
  let hue: Int
  /// Outermost ring first.
  let rings: [[Arc]]

  static func decode(_ key: String, small: Bool = false, subject: Subject = .device) -> MarkShape? {
    let bytes: [UInt8]? = subject == .person ? Array(key.utf8) : keyBytes(key)
    guard let bytes else { return nil }
    let h = Array(SHA256.hash(data: Array(subject.domain.utf8) + bytes))
    let geometry = small ? Geometry.small : Geometry.large
    let rings = geometry.radii.indices.map { k in
      let b = Array(h[(1 + 6 * k)..<(7 + 6 * k)])
      let cuts = 2 + Int(b[0]) % 3
      let weights = (0..<cuts).map { 0.4 + Double(b[2 + $0]) / 256 }
      let total = weights.reduce(0, +)
      let free = 360 - Double(cuts) * geometry.gap
      var at = Double(b[1]) / 256 * 360
      return weights.map { w in
        let sweep = free * w / total
        defer { at += sweep + geometry.gap }
        return Arc(start: at, sweep: sweep)
      }
    }
    return MarkShape(hue: Int(h[0]) % 6, rings: rings)
  }

  private static let symbols = Array("0123456789ABCDEFGHJKMNPQRSTVWXYZ")

  private static func keyBytes(_ text: String) -> [UInt8]? {
    let bare = text.filter { $0 != "-" && !$0.isWhitespace }
    if bare.count == 64, bare.allSatisfy(\.isHexDigit) {
      let digits = Array(bare)
      return (0..<32).compactMap { UInt8(String(digits[(2 * $0)...(2 * $0 + 1)]), radix: 16) }
    }
    let read = bare.uppercased().map { $0 == "O" ? "0" : $0 == "I" || $0 == "L" ? "1" : $0 }
    guard read.count == 103 else { return nil }
    var bits: [UInt8] = []
    for symbol in read {
      guard let value = symbols.firstIndex(of: symbol) else { return nil }
      for shift in stride(from: 4, through: 0, by: -1) { bits.append(UInt8(value >> shift & 1)) }
    }
    guard bits[0] == 0, bits[1] == 0, bits[2] == 0 else { return nil }
    return (0..<32).map { i in (0..<8).reduce(UInt8(0)) { $0 << 1 | bits[3 + 8 * i + $1] } }
  }
}
