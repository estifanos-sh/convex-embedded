import UIKit

extension NSAttributedString.Key {
  /// The marks a character carries, as a `Marks`: what the editor reads back for the formatting bar
  /// and for a character typed beside it.
  static let marks = NSAttributedString.Key("dev.convex.embedded.notes.marks")
}

/// The marks over one character, by key.
final class Marks: NSObject {
  let values: [String: JSON]

  init(_ values: [String: JSON]) {
    self.values = values
  }

  override func isEqual(_ object: Any?) -> Bool {
    (object as? Marks)?.values == values
  }

  override var hash: Int { values.keys.sorted().hashValue }
}

/// How a block's text looks: its type's font and color, and each mark drawn as the platform draws it.
enum Typeset {
  static let base: [String: JSON] = [
    "backgroundColor": .string("default"), "textColor": .string("default"),
    "textAlignment": .string("left"),
  ]

  static func font(_ type: String, _ props: [String: JSON]) -> UIFont {
    switch type {
    case "heading":
      switch Int(props["level"]?.number ?? 1) {
      case 1: return Figtree.font(Theme.sizeHeading1, .bold, .title1)
      case 2: return Figtree.font(Theme.sizeHeading2, .bold, .title2)
      default: return Figtree.font(Theme.sizeHeading3, .semibold, .title3)
      }
    case "codeBlock":
      return UIFontMetrics(forTextStyle: .body).scaledFont(for: .monospacedSystemFont(ofSize: Theme.sizeLabel, weight: .regular))
    default: return Figtree.font(Theme.sizeText)
    }
  }

  /// A color mark's text color, or with `background` its wash, by BlockNote's color names.
  static func color(_ name: String?, background: Bool = false) -> UIColor? {
    switch name {
    case "gray": background ? Theme.UI.washGray : Theme.UI.markGray
    case "brown": background ? Theme.UI.washBrown : Theme.UI.markBrown
    case "red": background ? Theme.UI.washRed : Theme.UI.markRed
    case "orange": background ? Theme.UI.washOrange : Theme.UI.markOrange
    case "yellow": background ? Theme.UI.washYellow : Theme.UI.markYellow
    case "green": background ? Theme.UI.washGreen : Theme.UI.markGreen
    case "blue": background ? Theme.UI.washBlue : Theme.UI.markBlue
    case "purple": background ? Theme.UI.washPurple : Theme.UI.markPurple
    case "pink": background ? Theme.UI.washPink : Theme.UI.markPink
    default: nil
    }
  }

  /// The attributes a run with `marks` shows in a block of `type`.
  static func attributes(_ marks: [String: JSON], _ type: String, _ props: [String: JSON])
    -> [NSAttributedString.Key: Any]
  {
    var font = font(type, props)
    var traits = font.fontDescriptor.symbolicTraits
    if marks["bold"] == .bool(true) { traits.insert(.traitBold) }
    if marks["italic"] == .bool(true) { traits.insert(.traitItalic) }
    if marks["code"] == .bool(true) {
      font = .monospacedSystemFont(ofSize: font.pointSize * 0.9, weight: traits.contains(.traitBold) ? .semibold : .regular)
    } else if let descriptor = font.fontDescriptor.withSymbolicTraits(traits) {
      font = UIFont(descriptor: descriptor, size: font.pointSize)
    } else if let descriptor = font.fontDescriptor.withSymbolicTraits(traits.subtracting(.traitItalic)) {
      font = UIFont(descriptor: descriptor, size: font.pointSize)
    }
    let checked = type == "checkListItem" && props["checked"] == .bool(true)
    var text = color(marks["textColor"].flatMap(\.string)) ?? color(props["textColor"]?.string) ?? Theme.UI.contentPrimary
    if checked { text = Theme.UI.contentTertiary }
    let paragraph = NSMutableParagraphStyle()
    paragraph.lineSpacing = type == "heading" ? 2 : 4
    switch props["textAlignment"]?.string {
    case "center": paragraph.alignment = .center
    case "right": paragraph.alignment = .right
    case "justify": paragraph.alignment = .justified
    default: paragraph.alignment = .natural
    }
    var attributes: [NSAttributedString.Key: Any] = [
      .font: font, .foregroundColor: text, .paragraphStyle: paragraph, .marks: Marks(marks),
    ]
    if marks["underline"] == .bool(true) || marks["link"] != nil {
      attributes[.underlineStyle] = NSUnderlineStyle.single.rawValue
    }
    if marks["strike"] == .bool(true) || checked {
      attributes[.strikethroughStyle] = NSUnderlineStyle.single.rawValue
    }
    // Figtree ships upright only, so an italic run leans the upright face as the web and Android
    // demos synthesize it.
    if marks["italic"] == .bool(true), !font.fontDescriptor.symbolicTraits.contains(.traitItalic) {
      attributes[.obliqueness] = 0.2
    }
    if marks["link"] != nil { attributes[.underlineColor] = Theme.UI.accentBase }
    if marks["code"] == .bool(true) { attributes[.backgroundColor] = Theme.UI.backgroundInset }
    if let background = color(marks["backgroundColor"].flatMap(\.string), background: true) {
      attributes[.backgroundColor] = background
    }
    return attributes
  }

  /// A block's rich text as its input shows it.
  static func attributed(_ rich: Rich, _ type: String, _ props: [String: JSON]) -> NSAttributedString {
    let scalars = Array(rich.text.unicodeScalars)
    var at = [[String: JSON]](repeating: [:], count: scalars.count)
    for mark in rich.marks {
      let from = max(0, mark.from)
      let to = min(scalars.count, mark.to)
      guard from < to else { continue }
      for index in from..<to { at[index][mark.key] = mark.value }
    }
    let result = NSMutableAttributedString()
    var start = 0
    while start < scalars.count {
      var end = start + 1
      while end < scalars.count, at[end] == at[start] { end += 1 }
      var run = String.UnicodeScalarView()
      run.append(contentsOf: scalars[start..<end])
      result.append(NSAttributedString(string: String(run), attributes: attributes(at[start], type, props)))
      start = end
    }
    return result
  }

  /// The marks a row holds from the UTF-16 offset `at` on, counted from there: what a split's new
  /// block is given once it exists.
  static func tail(_ rich: Rich, from at: Int) -> Rich {
    let text = rich.text
    let index = String.Index(utf16Offset: min(at, text.utf16.count), in: text)
    let cut = text.unicodeScalars[..<index].count
    let marks = rich.marks.compactMap { mark -> Mark? in
      guard mark.to > cut else { return nil }
      return Mark(from: max(mark.from, cut) - cut, to: mark.to - cut, key: mark.key, value: mark.value)
    }
    return Rich(text: String(text[index...]), marks: marks)
  }

  /// The text a table's cells hold, a row of cells per row, as BlockNote writes a table's content.
  static func cells(_ table: JSON?) -> [[String]] {
    guard case .array(let rows)? = table?["rows"] else { return [] }
    return rows.map { row in
      guard case .array(let cells)? = row["cells"] else { return [] }
      return cells.map { cell in
        if case .array(let inline) = cell { return plain(inline) }
        if case .array(let inline)? = cell["content"] { return plain(inline) }
        return ""
      }
    }
  }

  private static func plain(_ inline: [JSON]) -> String {
    inline.map { item in
      if case .string(let text)? = item["text"] { return text }
      if case .array(let runs)? = item["content"] { return plain(runs) }
      return ""
    }.joined()
  }
}

extension JSON {
  var string: String? {
    if case .string(let value) = self { value } else { nil }
  }
}
