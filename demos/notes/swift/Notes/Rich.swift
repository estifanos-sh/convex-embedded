import ConvexMobile
import Foundation

/// The edits a device lays onto its own copy of a title or a block's rich text before it writes
/// the whole value: `demos/notes/lib/title.ts` and `demos/notes/lib/rich.ts`, in Swift. Offsets in
/// a mark count Unicode scalars; an editor's native offsets count UTF-16 units.
enum Edits {
  struct Splice {
    let from: Int
    let to: Int
    let inserted: Int
  }

  private struct Span {
    var from: Int
    var to: Int
    var text: [Unicode.Scalar]
  }

  /// The title `current` becomes once the edit from `base` to `next` lands on it: the change
  /// placed where `base` still agrees with `current`, and `next` itself with no base.
  static func rebase(_ current: String, _ base: String?, _ next: String) -> String {
    placed(current, base, next).text
  }

  /// `rebase`, with where the edit landed: the splices in ascending order, each against the
  /// offsets of `current`.
  static func placed(_ current: String, _ base: String?, _ next: String) -> (text: String, splices: [Splice]) {
    let scalars = Array(current.unicodeScalars)
    let found = spans(scalars, base.map { Array($0.unicodeScalars) }, Array(next.unicodeScalars))
    var text = String.UnicodeScalarView()
    var at = 0
    for span in found {
      text.append(contentsOf: scalars[at..<span.from])
      text.append(contentsOf: span.text)
      at = span.to
    }
    text.append(contentsOf: scalars[at...])
    return (String(text), found.map { Splice(from: $0.from, to: $0.to, inserted: $0.text.count) })
  }

  private static func shared(_ left: [Unicode.Scalar], _ right: [Unicode.Scalar]) -> (prefix: Int, suffix: Int) {
    var prefix = 0
    while prefix < left.count, prefix < right.count, left[prefix] == right[prefix] { prefix += 1 }
    var suffix = 0
    while suffix + prefix < left.count, suffix + prefix < right.count,
      left[left.count - suffix - 1] == right[right.count - suffix - 1]
    {
      suffix += 1
    }
    return (prefix, suffix)
  }

  /// The spans of `current` to replace, in ascending order: every character the edit from `base`
  /// to `next` removes that the other writer's change from `base` to `current` did not touch, and
  /// the inserted text before that change, or after it when the edit began inside it.
  private static func spans(_ current: [Unicode.Scalar], _ base: [Unicode.Scalar]?, _ next: [Unicode.Scalar]) -> [Span] {
    guard let base else {
      let kept = shared(current, next)
      return [Span(from: kept.prefix, to: current.count - kept.suffix, text: Array(next[kept.prefix..<(next.count - kept.suffix)]))]
    }
    let changed = shared(base, next)
    let start = changed.prefix
    let end = base.count - changed.suffix
    let text = Array(next[start..<(next.count - changed.suffix)])
    let kept = shared(base, current)
    let tail = base.count - kept.suffix
    let shift = current.count - base.count
    let before = Span(from: start, to: max(start, min(end, kept.prefix)), text: [])
    let after = Span(from: min(end, max(start, tail)) + shift, to: end + shift, text: [])
    let inside = start > kept.prefix && start < tail
    let at = inside ? current.count - kept.suffix : (start <= kept.prefix ? start : start + shift)
    var found = [before, after].filter { $0.to > $0.from }
    if text.isEmpty { return found }
    if let merge = found.firstIndex(where: { $0.from == at }) {
      found[merge].text = text
    } else {
      found.append(Span(from: at, to: at, text: text))
      found.sort { $0.from < $1.from }
    }
    return found
  }

  /// The rich text after an editor's input changed from `base`, the text it showed, to `next`: the
  /// change laid onto `current` where `base` still stands, its marks following the text.
  static func typed(_ current: Rich, _ base: String?, _ next: String) -> Rich {
    let (text, splices) = placed(current.text, base, next)
    var marks = current.marks
    for splice in splices.reversed() { marks = shifted(marks, splice.from, splice.to, splice.inserted) }
    return Rich(text: text, marks: marks)
  }

  /// The marks after the scalars `from` to `to` became `inserted` scalars: a mark before the window
  /// stays, one after it moves with the text, and one the edit lands strictly inside grows over what
  /// was typed there.
  static func shifted(_ marks: [Mark], _ from: Int, _ to: Int, _ inserted: Int) -> [Mark] {
    let shift = inserted - (to - from)
    return marks.compactMap { mark in
      if mark.to <= from { return mark }
      if mark.from >= to { return Mark(from: mark.from + shift, to: mark.to + shift, key: mark.key, value: mark.value) }
      let end = max(from + inserted, mark.to + shift)
      return end > mark.from ? Mark(from: mark.from, to: end, key: mark.key, value: mark.value) : nil
    }
  }

  /// `marks` with `key` set to `value` over the scalars `from` to `to`, or cleared there on `.null`.
  static func marked(_ marks: [Mark], _ from: Int, _ to: Int, _ key: String, _ value: JSON) -> [Mark] {
    var kept: [Mark] = []
    for mark in marks {
      if mark.key != key || mark.to <= from || mark.from >= to {
        kept.append(mark)
        continue
      }
      if mark.from < from { kept.append(Mark(from: mark.from, to: from, key: mark.key, value: mark.value)) }
      if mark.to > to { kept.append(Mark(from: to, to: mark.to, key: mark.key, value: mark.value)) }
    }
    if value == .null || from >= to { return kept }
    return kept + [Mark(from: from, to: to, key: key, value: value)]
  }

  /// The scalar index of the UTF-16 offset `at` in `text`, clamped to the text; an offset inside a
  /// surrogate pair is taken as the scalar it splits.
  static func scalarAt(_ text: String, _ at: Int) -> Int {
    var units = 0
    var index = 0
    for scalar in text.unicodeScalars {
      units += scalar.utf16.count
      if units > at { return index }
      index += 1
    }
    return index
  }

  /// The UTF-16 offset `at` of `base`, the text an editor showed, in `current`, the text as it
  /// stands: past the change between them it moves with it; inside it, it lands at the change's end.
  static func mapped(_ current: String, _ base: String?, _ at: Int) -> Int {
    guard let base, base != current else { return at }
    let was = Array(base.utf16)
    let now = Array(current.utf16)
    var prefix = 0
    while prefix < was.count, prefix < now.count, was[prefix] == now[prefix] { prefix += 1 }
    var suffix = 0
    while suffix + prefix < was.count, suffix + prefix < now.count,
      was[was.count - suffix - 1] == now[now.count - suffix - 1]
    {
      suffix += 1
    }
    if at <= prefix { return at }
    if at >= was.count - suffix { return at + now.count - was.count }
    return now.count - suffix
  }

  /// The rich text with `key` set to `value` over the UTF-16 range `from` to `to` of the text an
  /// editor showed (`base`), or cleared there on `.null`.
  static func marked(_ current: Rich, from: Int, to: Int, key: String, value: JSON, base: String?) -> Rich {
    let start = scalarAt(current.text, mapped(current.text, base, from))
    let end = scalarAt(current.text, mapped(current.text, base, to))
    return Rich(text: current.text, marks: marked(current.marks, start, end, key, value))
  }
}
