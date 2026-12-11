import SwiftUI
import UIKit

/// A kind of block a person can turn a block into, with the props BlockNote gives a new one.
struct Kind: Identifiable, Equatable {
  let id: String
  let title: String
  let symbol: String
  let type: String
  let props: [String: JSON]
  let words: [String]

  static let all: [Kind] = [
    Kind(id: "text", title: "Text", symbol: "textformat", type: "paragraph", props: Typeset.base, words: ["paragraph", "plain"]),
    heading(1, "textformat.size.larger"),
    heading(2, "textformat.size"),
    heading(3, "textformat.size.smaller"),
    Kind(id: "bullet", title: "Bulleted list", symbol: "list.bullet", type: "bulletListItem", props: Typeset.base, words: ["unordered", "ul", "-"]),
    Kind(
      id: "numbered", title: "Numbered list", symbol: "list.number", type: "numberedListItem", props: Typeset.base,
      words: ["ordered", "ol", "1."]),
    Kind(
      id: "todo", title: "To-do list", symbol: "checklist", type: "checkListItem",
      props: Typeset.base.merging(["checked": .bool(false)]) { $1 }, words: ["check", "task", "[]"]),
    Kind(
      id: "toggle", title: "Toggle list", symbol: "chevron.right.square", type: "toggleListItem", props: Typeset.base,
      words: ["collapse", "fold"]),
    Kind(
      id: "quote", title: "Quote", symbol: "text.quote", type: "quote",
      props: ["backgroundColor": .string("default"), "textColor": .string("default")], words: ["blockquote", ">"]),
    Kind(
      id: "code", title: "Code", symbol: "chevron.left.forwardslash.chevron.right", type: "codeBlock",
      props: ["language": .string("text")], words: ["snippet", "```"]),
    Kind(id: "divider", title: "Divider", symbol: "minus", type: "divider", props: [:], words: ["rule", "line", "hr", "---"]),
    Kind(id: "callout", title: "Callout", symbol: "lightbulb", type: "callout", props: Typeset.base, words: ["note", "info", "tip"]),
  ]

  /// A slash command's photo-library pick: an `image` block placed after the block, not a turn.
  static let image = Kind(id: "image", title: "Image", symbol: "photo", type: "image", props: [:], words: ["photo", "picture", "img"])

  private static func heading(_ level: Int, _ symbol: String) -> Kind {
    Kind(
      id: "h\(level)", title: "Heading \(level)", symbol: symbol, type: "heading",
      props: Typeset.base.merging(["level": .number(Double(level))]) { $1 }, words: ["title", "h\(level)", String(repeating: "#", count: level)])
  }

  /// The kind a block of `type` with `props` is.
  static func of(_ type: String, _ props: [String: JSON]) -> Kind {
    if type == "heading" {
      let level = Int(props["level"]?.number ?? 1)
      return all.first { $0.id == "h\(level)" } ?? all[1]
    }
    return all.first { $0.type == type } ?? all[0]
  }

  /// The kinds a slash command's words name, best first.
  static func matching(_ query: String) -> [Kind] {
    let words = query.lowercased()
    let all = all + [image]
    guard !words.isEmpty else { return all }
    let starts = all.filter { $0.title.lowercased().hasPrefix(words) || $0.id.hasPrefix(words) }
    let rest = all.filter { kind in
      !starts.contains(kind)
        && (kind.title.lowercased().contains(words) || kind.words.contains { $0.hasPrefix(words) })
    }
    return starts + rest
  }

  /// This kind's props, keeping the colors and alignment the block had.
  func props(keeping old: [String: JSON]) -> [String: JSON] {
    var props = self.props
    for key in ["backgroundColor", "textColor", "textAlignment"] where props[key] != nil {
      if let value = old[key] { props[key] = value }
    }
    return props
  }

  var text: Bool { type != "divider" }
}

/// The keyboard's toolbar, the system's own bar above the keyboard: the block's kind and its marks
/// as menus, nesting, selecting blocks and hiding the keyboard; while a slash command is typed, the
/// kinds its words match. Its menus read the marks and kind when they open.
@MainActor
final class Toolbar {
  enum Act {
    case mark(String)
    case link
    case turn(Kind)
    case indent
    case outdent
    case select
    case done
  }

  var marks: Set<String> = []
  var kind = Kind.all[0]
  var act: (Act) -> Void = { _ in }
  /// The slash command's kinds, best first; none while no slash command is typed.
  var matches: [Kind] = [] {
    didSet { if matches != oldValue { show() } }
  }
  var highlighted = 0 {
    didSet { if highlighted != oldValue { show() } }
  }
  var choose: (Kind) -> Void = { _ in }
  let bar = UIToolbar(frame: CGRect(x: 0, y: 0, width: 320, height: 44))

  /// The slash command's kinds the bar holds; the rest are under More.
  private static let shown = 2

  init() {
    bar.autoresizingMask = .flexibleWidth
    bar.tintColor = Theme.UI.accentBase
    bar.sizeToFit()
    show()
  }

  private func show() {
    bar.setItems(matches.isEmpty ? formatting : kinds, animated: false)
  }

  private var formatting: [UIBarButtonItem] {
    [
      UIBarButtonItem(
        title: "Turn into", image: UIImage(systemName: "textformat"), primaryAction: nil,
        menu: UIMenu(children: [
          UIDeferredMenuElement.uncached { [weak self] done in
            guard let self else { return done([]) }
            done(Kind.all.map { kind in self.action(kind, on: kind == self.kind) { $0.act(.turn(kind)) } })
          }
        ])),
      UIBarButtonItem(
        title: "Format", image: UIImage(systemName: "bold.italic.underline"), primaryAction: nil,
        menu: UIMenu(children: [
          UIDeferredMenuElement.uncached { [weak self] done in
            guard let self else { return done([]) }
            done(
              Self.marks.map { key, title, symbol in
                self.action(title, symbol, on: self.marks.contains(key)) { $0.act(.mark(key)) }
              } + [self.action("Link…", "link", on: self.marks.contains("link")) { $0.act(.link) }])
          }
        ])),
      button("decrease.indent", "Outdent", .outdent),
      button("increase.indent", "Indent", .indent),
      button("checkmark.circle", "Select blocks", .select),
      .flexibleSpace(),
      button("keyboard.chevron.compact.down", "Hide keyboard", .done),
    ]
  }

  private static let marks = [
    ("bold", "Bold", "bold"), ("italic", "Italic", "italic"), ("underline", "Underline", "underline"),
    ("strike", "Strikethrough", "strikethrough"), ("code", "Code", "chevron.left.forwardslash.chevron.right"),
  ]

  private var kinds: [UIBarButtonItem] {
    var items = matches.prefix(Self.shown).enumerated().map { index, kind in
      prominent(
        UIBarButtonItem(primaryAction: UIAction(title: kind.title) { [weak self] _ in self?.choose(kind) }),
        index == highlighted)
    }
    if matches.count > Self.shown {
      let more = matches.dropFirst(Self.shown).map { kind in action(kind, on: false) { $0.choose(kind) } }
      items.append(
        prominent(
          UIBarButtonItem(
            title: "More", image: UIImage(systemName: "ellipsis"), primaryAction: nil, menu: UIMenu(children: more)),
          highlighted >= Self.shown))
    }
    return items + [.flexibleSpace()]
  }

  private func prominent(_ item: UIBarButtonItem, _ on: Bool) -> UIBarButtonItem {
    if on { item.style = .prominent }
    return item
  }

  private func button(_ symbol: String, _ label: String, _ act: Act) -> UIBarButtonItem {
    let item = UIBarButtonItem(
      primaryAction: UIAction(title: label, image: UIImage(systemName: symbol)) { [weak self] _ in self?.act(act) })
    item.accessibilityLabel = label
    return item
  }

  private func action(_ kind: Kind, on: Bool, _ run: @escaping (Toolbar) -> Void) -> UIAction {
    action(kind.title, kind.symbol, on: on, run)
  }

  private func action(_ title: String, _ symbol: String, on: Bool, _ run: @escaping (Toolbar) -> Void) -> UIAction {
    UIAction(title: title, image: UIImage(systemName: symbol), state: on ? .on : .off) { [weak self] _ in
      if let self { run(self) }
    }
  }
}

/// What a selection of blocks can do, which the page's bottom toolbar shows while blocks are selected.
@MainActor @Observable
final class Selection {
  enum Act {
    case copy
    case cut
    case paste
    case delete
    case turn(Kind)
    case done
  }

  /// How many blocks are selected while the editor selects blocks; nil while it writes.
  var count: Int?
  @ObservationIgnored var act: (Act) -> Void = { _ in }
}

/// The page's bottom toolbar while blocks are selected, as Mail and Files swap theirs: what the
/// selection can do, and Done.
struct SelectionBar: ToolbarContent {
  let selection: Selection
  let count: Int

  var body: some ToolbarContent {
    ToolbarItemGroup(placement: .bottomBar) {
      Group {
        Menu("Turn into", systemImage: "arrow.triangle.2.circlepath") {
          ForEach(Kind.all.filter(\.text)) { kind in
            Button(kind.title, systemImage: kind.symbol) { selection.act(.turn(kind)) }
          }
        }
        Button("Copy", systemImage: "doc.on.doc") { selection.act(.copy) }
        Button("Cut", systemImage: "scissors") { selection.act(.cut) }
        Button("Paste", systemImage: "doc.on.clipboard") { selection.act(.paste) }
        Button("Delete", systemImage: "trash", role: .destructive) { selection.act(.delete) }
      }
      .disabled(count == 0)
    }
    ToolbarSpacer(.flexible, placement: .bottomBar)
    ToolbarItem(placement: .bottomBar) {
      Button("Done", systemImage: "checkmark") { selection.act(.done) }
        .buttonStyle(.glassProminent)
        .accessibilityValue(count == 1 ? "1 block selected" : "\(count) blocks selected")
    }
  }
}
