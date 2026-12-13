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

/// The keyboard's bar above the keyboard, one row of system glass pills that scrolls sideways: the
/// block's kind as a menu, its marks, nesting and selecting blocks, with hiding the keyboard held
/// at the trailing end; while a slash command is typed, every kind its words match, the
/// highlighted one tinted. Switching between the two crossfades.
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

  var marks: Set<String> = [] {
    didSet { if marks != oldValue, position == nil { show() } }
  }
  var kind = Kind.all[0] {
    didSet { if kind != oldValue, position == nil { show() } }
  }
  var act: (Act) -> Void = { _ in }
  private enum Command: Equatable {
    case idle
    case dismissed(Int)
    case matched(at: Int, kinds: [Kind], selected: Int)
  }
  private var command = Command.idle
  var position: Int? {
    if case .matched(let at, _, _) = command { at } else { nil }
  }
  var selected: Kind? {
    if case .matched(_, let kinds, let index) = command { kinds[index] } else { nil }
  }

  func update(_ line: NSString, caret: NSRange) {
    guard let at = EditorController.slashCommand(line, caret: caret) else { return reset() }
    guard command != .dismissed(at) else { return }
    let query = line.substring(with: NSRange(location: at + 1, length: caret.location - at - 1))
    let kinds = Kind.matching(query)
    guard !kinds.isEmpty else { return reset() }
    if case .matched(at, kinds, _) = command { return }
    let opening = position == nil
    command = .matched(at: at, kinds: kinds, selected: 0)
    bar.show(pills, end: end, crossfade: opening, start: true)
  }

  func reset() {
    let closing = position != nil
    command = .idle
    if closing { bar.show(pills, end: end, crossfade: true, start: true) }
  }

  func press(_ key: UIKey) -> Bool {
    guard case .matched(let at, let kinds, let index) = command else { return false }
    let next: Int
    switch key.keyCode {
    case .keyboardUpArrow: next = (index + kinds.count - 1) % kinds.count
    case .keyboardDownArrow: next = (index + 1) % kinds.count
    case .keyboardEscape:
      reset()
      command = .dismissed(at)
      return true
    default: return false
    }
    command = .matched(at: at, kinds: kinds, selected: next)
    show()
    bar.reveal(next)
    return true
  }
  var choose: (Kind) -> Void = { _ in }
  let bar = KeyStrip(frame: CGRect(x: 0, y: 0, width: 320, height: KeyStrip.height))

  init() {
    show()
  }

  private func show() {
    bar.show(pills, end: end, crossfade: false, start: false)
  }

  private var pills: [UIButton] {
    guard case .matched(_, let kinds, let selected) = command else { return formatting }
    return kinds.enumerated().map { index, kind in
      let title = kind.type == "heading" ? kind.id.uppercased() : kind.title
      return pill(title, kind.symbol, kind.title, on: index == selected) { $0.choose(kind) }
    }
  }

  private lazy var end = pill(nil, "keyboard.chevron.compact.down", "Hide keyboard", on: false) {
    $0.act(.done)
  }

  private var formatting: [UIButton] {
    let turn = Self.pill(kind.title, kind.symbol, "Turn into", on: false)
    turn.configuration?.indicator = .popup
    turn.showsMenuAsPrimaryAction = true
    turn.menu = UIMenu(title: "Turn into", children: Kind.all.map { kind in
      UIAction(title: kind.title, image: UIImage(systemName: kind.symbol), state: kind == self.kind ? .on : .off) {
        [weak self] _ in self?.act(.turn(kind))
      }
    })
    return [turn]
      + Self.marks.map { key, label, symbol in pill(nil, symbol, label, on: marks.contains(key)) { $0.act(.mark(key)) } }
      + [
        pill(nil, "link", "Link", on: marks.contains("link")) { $0.act(.link) },
        pill(nil, "decrease.indent", "Outdent", on: false) { $0.act(.outdent) },
        pill(nil, "increase.indent", "Indent", on: false) { $0.act(.indent) },
        pill(nil, "checkmark.circle", "Select blocks", on: false) { $0.act(.select) },
      ]
  }

  private static let marks = [
    ("bold", "Bold", "bold"), ("italic", "Italic", "italic"), ("underline", "Underline", "underline"),
    ("strike", "Strikethrough", "strikethrough"), ("code", "Code", "chevron.left.forwardslash.chevron.right"),
  ]

  private func pill(_ title: String?, _ symbol: String, _ label: String, on: Bool, _ run: @escaping (Toolbar) -> Void)
    -> UIButton
  {
    let button = Self.pill(title, symbol, label, on: on)
    button.addAction(UIAction { [weak self] _ in if let self { run(self) } }, for: .primaryActionTriggered)
    return button
  }

  /// One pill: an icon and, when it has one, a label; the state it is in is a light accent tint.
  private static func pill(_ title: String?, _ symbol: String, _ label: String, on: Bool) -> UIButton {
    var config: UIButton.Configuration = on ? .tinted() : .glass()
    config.image = UIImage(systemName: symbol)
    config.preferredSymbolConfigurationForImage = UIImage.SymbolConfiguration(textStyle: .subheadline, scale: .medium)
    config.imagePadding = Theme.spaceSm - 2
    config.cornerStyle = .capsule
    config.baseForegroundColor = Theme.UI.contentPrimary
    config.title = title
    config.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { attributes in
      var attributes = attributes
      attributes.font = UIFontMetrics(forTextStyle: .subheadline).scaledFont(for: .systemFont(ofSize: 15, weight: .medium))
      return attributes
    }
    config.contentInsets = title == nil
      ? NSDirectionalEdgeInsets(top: 0, leading: 0, bottom: 0, trailing: 0)
      : NSDirectionalEdgeInsets(top: 0, leading: Theme.spaceMd, bottom: 0, trailing: Theme.spaceLg - 2)
    let button = UIButton(configuration: config)
    button.tintColor = Theme.UI.accentBase
    button.accessibilityLabel = label
    if on { button.accessibilityTraits.insert(.selected) }
    button.heightAnchor.constraint(equalToConstant: KeyStrip.pill).isActive = true
    button.setContentHuggingPriority(.required, for: .horizontal)
    button.setContentCompressionResistancePriority(.required, for: .horizontal)
    if title == nil { button.widthAnchor.constraint(equalToConstant: KeyStrip.pill + Theme.spaceSm).isActive = true }
    return button
  }
}

/// Shortcuts scroll independently of the keyboard dismissal control.
final class KeyStrip: UIView {
  static let height: CGFloat = 52
  static let pill: CGFloat = 36

  private let scroll = UIScrollView()
  private let row = UIStackView()
  private let tail = UIStackView()

  override init(frame: CGRect) {
    super.init(frame: frame)
    autoresizingMask = .flexibleWidth
    backgroundColor = .clear
    scroll.showsHorizontalScrollIndicator = false
    scroll.alwaysBounceHorizontal = true
    scroll.contentInset = UIEdgeInsets(top: 0, left: Theme.spaceMd, bottom: 0, right: Theme.spaceMd)
    row.axis = .horizontal
    row.alignment = .center
    row.spacing = Theme.spaceSm
    let divider = UIView()
    divider.backgroundColor = .separator
    divider.widthAnchor.constraint(equalToConstant: 1).isActive = true
    divider.heightAnchor.constraint(equalToConstant: Theme.spaceXxl).isActive = true
    let outer = UIStackView(arrangedSubviews: [scroll, divider, tail])
    outer.alignment = .center
    outer.spacing = Theme.spaceSm
    for view in [outer, scroll, row] { view.translatesAutoresizingMaskIntoConstraints = false }
    addSubview(outer)
    scroll.addSubview(row)
    NSLayoutConstraint.activate([
      outer.leadingAnchor.constraint(equalTo: safeAreaLayoutGuide.leadingAnchor),
      outer.trailingAnchor.constraint(equalTo: safeAreaLayoutGuide.trailingAnchor, constant: -Theme.spaceMd),
      outer.topAnchor.constraint(equalTo: topAnchor),
      outer.bottomAnchor.constraint(equalTo: bottomAnchor),
      scroll.heightAnchor.constraint(equalTo: outer.heightAnchor),
      row.leadingAnchor.constraint(equalTo: scroll.contentLayoutGuide.leadingAnchor),
      row.trailingAnchor.constraint(equalTo: scroll.contentLayoutGuide.trailingAnchor),
      row.topAnchor.constraint(equalTo: scroll.contentLayoutGuide.topAnchor),
      row.bottomAnchor.constraint(equalTo: scroll.contentLayoutGuide.bottomAnchor),
      row.heightAnchor.constraint(equalTo: scroll.frameLayoutGuide.heightAnchor),
    ])
  }

  required init?(coder: NSCoder) { nil }

  override var intrinsicContentSize: CGSize { CGSize(width: UIView.noIntrinsicMetric, height: Self.height) }

  /// Replaces the pills; `start` scrolls back to the first, `crossfade` fades the old row out over
  /// the new one.
  func show(_ pills: [UIButton], end: UIButton, crossfade: Bool, start: Bool) {
    let old = crossfade && window != nil && !UIAccessibility.isReduceMotionEnabled ? snapshotView(afterScreenUpdates: false) : nil
    UIView.performWithoutAnimation {
      for view in row.arrangedSubviews { view.removeFromSuperview() }
      for pill in pills { row.addArrangedSubview(pill) }
      if end.superview == nil { tail.addArrangedSubview(end) }
      if start { scroll.contentOffset = CGPoint(x: -scroll.adjustedContentInset.left, y: 0) }
      layoutIfNeeded()
    }
    guard let old else { return }
    addSubview(old)
    UIView.animate(withDuration: Theme.motionStandard, delay: 0, options: [.allowUserInteraction]) {
      old.alpha = 0
    } completion: { _ in
      old.removeFromSuperview()
    }
  }

  /// Scrolls the pill at `index` into view.
  func reveal(_ index: Int) {
    guard row.arrangedSubviews.indices.contains(index) else { return }
    layoutIfNeeded()
    let frame = row.convert(row.arrangedSubviews[index].frame, to: scroll)
    scroll.scrollRectToVisible(frame.insetBy(dx: -Theme.spaceXxxl, dy: 0), animated: !UIAccessibility.isReduceMotionEnabled)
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
        Menu("More", systemImage: Icon.more.symbol) {
          Button("Delete blocks", systemImage: "trash", role: .destructive) { selection.act(.delete) }
        }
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
