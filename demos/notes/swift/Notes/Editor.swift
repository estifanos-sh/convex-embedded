import SwiftUI
import UIKit
import UniformTypeIdentifiers

/// A document's body as a list of blocks, each its own text input, laid out only while on screen,
/// under `header`, which scrolls with them.
struct BlockEditor<Header: View>: UIViewControllerRepresentable {
  let content: Body
  let selection: Selection
  let perf: Perf
  let header: Header

  func makeUIViewController(context: Context) -> EditorController {
    EditorController(content: content, selection: selection, perf: perf, header: AnyView(header))
  }

  func updateUIViewController(_ controller: EditorController, context: Context) {
    controller.header = AnyView(header)
  }
}

/// The block editor: it shows the rows, keeps the caret, and turns each thing a person does into
/// one intent of `blocks.ts`. Where a block's text or shape changes is decided there; a block here
/// shows its row, except the one being typed into, which shows its keystrokes until they land.
final class EditorController: UIViewController, UICollectionViewDelegate, UITextViewDelegate,
  UICollectionViewDragDelegate, UICollectionViewDropDelegate, UIGestureRecognizerDelegate, UIImagePickerControllerDelegate,
  UINavigationControllerDelegate
{
  static let blocksType = "dev.convex.embedded.notes.blocks"

  let content: Body
  private let perf: Perf
  /// The blocks selected, which the page's bottom toolbar acts on while blocks are selected.
  private let picking: Selection
  var selecting: Bool { picking.count != nil }
  private var collection: UICollectionView!
  private var source: UICollectionViewDiffableDataSource<Int, String>!
  private var lines: [Line] = []
  private var places: [String: Int] = [:]
  private var walks = 0
  /// The head the list left out at its last answer: the lead field shows it.
  private var hidden: String?
  private var items: [String: String] = [:]
  private weak var active: BlockTextView?
  /// Where the caret goes once the block a structural intent made or kept is laid out.
  private struct Target {
    var id: String
    let at: Int
    let x: CGFloat?
    let below: Bool
  }

  /// Keystrokes held, typed into the block the caret lands in: none held, held while `count`
  /// structural intents run (the caret waiting on `target` once one landed), or held while the
  /// caret waits for `target`'s block to be laid out.
  private enum Hold {
    case free
    case restructured(count: Int, target: Target?, held: String)
    case aimed(Target, held: String)

    var free: Bool {
      if case .free = self { true } else { false }
    }

    var restructured: Bool {
      if case .restructured = self { true } else { false }
    }

    func plus(_ text: String) -> Hold {
      switch self {
      case .free: self
      case .restructured(let count, let target, let held): .restructured(count: count, target: target, held: held + text)
      case .aimed(let target, let held): .aimed(target, held: held + text)
      }
    }
  }

  private var hold: Hold = .free
  /// The head a slash command on the lead field turned into another kind, and where in it the
  /// caret goes once the list shows it.
  private var raised: (id: String, at: Int)?
  /// Whether a dropped block's move is the next change of order, which the list animates.
  private var dropped = false
  /// Marks the formatting bar armed at a caret, given to what is typed there next.
  private var armed: [String: JSON] = [:]
  private var typed: NSRange?
  /// The block a slash command's image goes after, and that block's parent, while the picker is up.
  private var placing: (String, String?)?
  private var slashAt: Int?
  private var dismissedSlash: Int?
  private var keyAt: ContinuousClock.Instant?
  private var observer: CFRunLoopObserver?

  var accessory: UIView { formatting.bar }

  private let formatting = Toolbar()

  /// What the page shows above its blocks: the list's section header, so it scrolls with them and a
  /// focused block is scrolled into view below it.
  var header: AnyView {
    didSet { headerView?.contentConfiguration = Self.hosting(header) }
  }
  private weak var headerView: UICollectionViewListCell?

  private static func hosting(_ header: AnyView) -> UIHostingConfiguration<AnyView, EmptyView> {
    UIHostingConfiguration { header }.margins(.all, 0)
  }

  init(content: Body, selection: Selection, perf: Perf, header: AnyView) {
    self.content = content
    self.header = header
    picking = selection
    self.perf = perf
    super.init(nibName: nil, bundle: nil)
  }

  required init?(coder: NSCoder) { nil }

  override func viewDidLoad() {
    super.viewDidLoad()
    var list = UICollectionLayoutListConfiguration(appearance: .plain)
    list.showsSeparators = false
    list.backgroundColor = .clear
    list.headerMode = .supplementary
    // A plain list pins its section header; this one scrolls away with the page.
    let layout = UICollectionViewCompositionalLayout { _, environment in
      let section = NSCollectionLayoutSection.list(using: list, layoutEnvironment: environment)
      for item in section.boundarySupplementaryItems { item.pinToVisibleBounds = false }
      return section
    }
    collection = UICollectionView(frame: view.bounds, collectionViewLayout: layout)
    collection.autoresizingMask = [.flexibleWidth, .flexibleHeight]
    collection.backgroundColor = .clear
    collection.keyboardDismissMode = .interactive
    collection.selfSizingInvalidation = .enabledIncludingConstraints
    collection.allowsMultipleSelectionDuringEditing = true
    collection.allowsSelection = false
    collection.contentInset.bottom = 160
    collection.delegate = self
    collection.dragDelegate = self
    collection.dropDelegate = self
    collection.dragInteractionEnabled = true
    view.addSubview(collection)
    let below = UITapGestureRecognizer(target: self, action: #selector(tappedBelow(_:)))
    below.delegate = self
    collection.addGestureRecognizer(below)
    // Typeset's fonts are scaled when a block is filled, so a size change fills every block again.
    registerForTraitChanges([UITraitPreferredContentSizeCategory.self]) { (editor: EditorController, _) in
      for path in editor.collection.indexPathsForVisibleItems where editor.lines.indices.contains(path.item) {
        editor.refill(editor.lines[path.item].id)
      }
      editor.collection.collectionViewLayout.invalidateLayout()
    }

    let texts = UICollectionView.CellRegistration<TextCell, String> { [unowned self] cell, path, _ in
      guard let line = line(at: path), let row = row(line.id) else { return }
      cell.fill(row, line, open: !content.collapsed.contains(line.id), editor: self)
    }
    let rules = UICollectionView.CellRegistration<RuleCell, String> { [unowned self] cell, path, _ in
      if let line = line(at: path) { cell.fill(line) }
    }
    let media = UICollectionView.CellRegistration<MediaCell, String> { [unowned self] cell, path, _ in
      guard let line = line(at: path), let row = row(line.id) else { return }
      cell.fill(row, line, file: content.file) { [weak self] in self?.collection.collectionViewLayout.invalidateLayout() }
    }
    source = UICollectionViewDiffableDataSource(collectionView: collection) { [unowned self] view, path, id in
      switch Self.shape(line(at: path).flatMap { row($0.id) }) {
      case .text: view.dequeueConfiguredReusableCell(using: texts, for: path, item: id)
      case .rule: view.dequeueConfiguredReusableCell(using: rules, for: path, item: id)
      case .media: view.dequeueConfiguredReusableCell(using: media, for: path, item: id)
      }
    }
    let heads = UICollectionView.SupplementaryRegistration<UICollectionViewListCell>(
      elementKind: UICollectionView.elementKindSectionHeader
    ) { [unowned self] cell, _, _ in
      cell.contentConfiguration = Self.hosting(header)
      cell.backgroundConfiguration = .clear()
      headerView = cell
    }
    source.supplementaryViewProvider = { view, _, path in
      view.dequeueConfiguredReusableSupplementary(using: heads, for: path)
    }
    formatting.choose = { [weak self] kind in self?.choose(kind) }
    picking.act = { [weak self] act in self?.pick(act) }
    content.answered = { [weak self] changed in self?.answer(changed) }
    content.renamed = { [weak self] old, new in self?.rename(old, new) }
    content.keyboard = { [weak self] text in self?.keyboard(text) }
    content.shown = { [weak self] id in
      guard let self, let input = self.field(id) else { return nil }
      return self.shown(input)
    }
    content.enterHead = { [weak self] at, rich in self?.enter(head: at, rich) }
    content.slashHead = { [weak self] id, kind, at, command, text in
      self?.chose(head: id, kind, at: at, command: command, text: text)
    }
    watchKeystrokes()
    answer(Set(content.rows.keys))
  }

  override func viewDidAppear(_ animated: Bool) {
    super.viewDidAppear(animated)
    content.appeared?()
  }

  enum Shape { case text, rule, media }

  /// A copy of text an input holds: the string it hands out is its storage, which its next
  /// keystroke rewrites under any write still holding it.
  static func owned(_ text: String) -> String {
    String(decoding: Array(text.utf8), as: UTF8.self)
  }

  static func shape(_ row: BlockRow?) -> Shape {
    switch row?.type {
    case "divider": .rule
    case "image", "video", "audio", "file", "table": .media
    default: row?.table == nil ? .text : .media
    }
  }

  private func line(_ id: String) -> Line? {
    places[id].map { lines[$0] }
  }

  private func line(at path: IndexPath) -> Line? {
    lines.indices.contains(path.item) ? lines[path.item] : nil
  }

  /// The list's item for a block: the id it was first laid under, so a block refiled under a new
  /// id keeps its cell, and the caret in it.
  private func item(_ id: String) -> String { items[id] ?? id }

  private func row(_ id: String) -> BlockRow? { content.rows[id] }

  // MARK: Rows

  /// The rows answered: the list takes their order, and each block whose row changed shows it again.
  private func answer(_ changed: Set<String>) {
    let head = content.head
    let next = content.lines.filter { $0.id != head }
    var stale = changed
    if let active { stale.insert(active.id) }
    let resumed = walks == content.walks && next.count >= lines.count && head == hidden
    hidden = head
    walks = content.walks
    if resumed || (next.count == lines.count && zip(next, lines).allSatisfy { $0.id == $1.id }) {
      let from = lines.count
      if resumed {
        for id in stale {
          if let at = places[id], at < from, next[at] != lines[at] { lines[at] = next[at] }
        }
      } else {
        for (index, line) in next.enumerated() where line != lines[index] { stale.insert(line.id) }
        lines = next
      }
      let reshaped = stale.filter { id in
        guard let path = places[id].map({ IndexPath(item: $0, section: 0) }) else { return false }
        let cell = collection.cellForItem(at: path)
        let want = Self.shape(row(id))
        let has: Shape? = cell is TextCell ? .text : cell is RuleCell ? .rule : cell is MediaCell ? .media : nil
        return has != nil && has != want
      }
      if from < next.count || !reshaped.isEmpty {
        var snapshot = source.snapshot()
        if from < next.count {
          for at in from..<next.count { places[next[at].id] = at }
          lines.append(contentsOf: next[from...])
          snapshot.appendItems(next[from...].map { item($0.id) })
        }
        snapshot.reloadItems(reshaped.map(item))
        source.apply(snapshot, animatingDifferences: false)
      }
      for id in stale where !reshaped.contains(id) { refill(id) }
    } else {
      let was = lines
      let wasPlaces = places
      lines = next
      places = Dictionary(uniqueKeysWithValues: lines.enumerated().map { ($1.id, $0) })
      var snapshot = NSDiffableDataSourceSnapshot<Int, String>()
      snapshot.appendSections([0])
      snapshot.appendItems(lines.map { item($0.id) })
      var reshaped: Set<String> = []
      for path in collection.indexPathsForVisibleItems where was.indices.contains(path.item) {
        let id = was[path.item].id
        guard places[id] != nil, let cell = collection.cellForItem(at: path) else { continue }
        let has: Shape = cell is TextCell ? .text : cell is RuleCell ? .rule : .media
        if has != Self.shape(row(id)) { reshaped.insert(id) }
      }
      snapshot.reloadItems(reshaped.map(item))
      source.apply(snapshot, animatingDifferences: dropped)
      dropped = false
      var shown = Set(collection.indexPathsForVisibleItems)
      if let active, let at = places[active.id] { shown.insert(IndexPath(item: at, section: 0)) }
      for path in shown where lines.indices.contains(path.item) {
        let line = lines[path.item]
        guard let at = wasPlaces[line.id], !reshaped.contains(line.id), stale.contains(line.id) || was[at] != line else { continue }
        refill(line.id)
      }
    }
    switch hold {
    case .aimed(let target, let held)
    where places[target.id] == nil && !content.follows(target.id) && target.id != head:
      hold = .free
      release(held)
    case .restructured(let count, let target?, let held)
    where places[target.id] == nil && !content.follows(target.id) && target.id != head:
      hold = .restructured(count: count, target: nil, held: held)
    default: break
    }
    land()
    if let (id, at) = raised, places[id] != nil {
      raised = nil
      focus(id, at: at)
    }
    if let active { update(active) }
  }

  /// The block `old` is now `new`: the caret in it, and where the caret is to land, go with it.
  private func rename(_ old: String, _ new: String) {
    items[new] = items.removeValue(forKey: old) ?? old
    lines = lines.map { line in
      guard line.id == old || line.parent == old else { return line }
      return Line(
        id: line.id == old ? new : line.id, parent: line.parent == old ? new : line.parent, depth: line.depth,
        number: line.number, children: line.children)
    }
    if let index = places.removeValue(forKey: old) { places[new] = index }
    if let active, active.id == old { active.id = new }
    switch hold {
    case .restructured(let count, var target?, let held) where target.id == old:
      target.id = new
      hold = .restructured(count: count, target: target, held: held)
    case .aimed(var target, let held) where target.id == old:
      target.id = new
      hold = .aimed(target, held: held)
    default: break
    }
    if placing?.0 == old { placing?.0 = new }
  }

  /// Shows a block's row again in its cell, if it is on screen.
  private func refill(_ id: String) {
    guard let index = places[id], let row = row(id) else { return }
    let cell = collection.cellForItem(at: IndexPath(item: index, section: 0))
    if let cell = cell as? TextCell {
      cell.fill(row, lines[index], open: !content.collapsed.contains(id), editor: self)
      cell.fit()
    } else if let cell = cell as? RuleCell {
      cell.fill(lines[index])
    } else if let cell = cell as? MediaCell {
      cell.fill(row, lines[index], file: content.file) { [weak self] in self?.collection.collectionViewLayout.invalidateLayout() }
    }
  }

  // MARK: Caret

  private func focus(_ id: String, at: Int, x: CGFloat? = nil, below: Bool = false) {
    let target = Target(id: id, at: at, x: x, below: below)
    switch hold {
    case .free: hold = .aimed(target, held: "")
    case .restructured(let count, _, let held): hold = .restructured(count: count, target: target, held: held)
    case .aimed(_, let held): hold = .aimed(target, held: held)
    }
    land()
  }

  /// Puts the caret where `target` asks, once its block is laid out, and types what was held.
  private func land() {
    guard case .aimed(let target, _) = hold else { return }
    if target.id == content.head, places[target.id] == nil, let caret = content.leadCaret {
      guard case .aimed(_, let held) = hold else { return }
      hold = .free
      caret(target.at, held)
      return
    }
    guard let index = places[target.id] else { return }
    let path = IndexPath(item: index, section: 0)
    if collection.cellForItem(at: path) == nil {
      collection.scrollToItem(at: path, at: .centeredVertically, animated: false)
      collection.layoutIfNeeded()
    }
    guard let cell = collection.cellForItem(at: path) as? TextCell else { return }
    let input = cell.input
    if !input.isFirstResponder { input.becomeFirstResponder() }
    if let x = target.x {
      let y = target.below ? 2 : input.bounds.maxY - 2
      if let position = input.closestPosition(to: CGPoint(x: x, y: y)) {
        input.selectedTextRange = input.textRange(from: position, to: position)
      }
    } else {
      input.selectedRange = NSRange(location: min(target.at, (input.text as NSString).length), length: 0)
    }
    collection.scrollRectToVisible(cell.frame.insetBy(dx: 0, dy: -24), animated: false)
    guard case .aimed(_, let held) = hold else { return }
    hold = .free
    if !held.isEmpty { input.insertText(held) }
  }

  /// A structural intent: the caret waits for the block it lands in, and keystrokes are held
  /// until then rather than typed into a block about to change shape.
  private func restructure(_ work: @escaping () async -> (id: String, at: Int)?) {
    switch hold {
    case .free: hold = .restructured(count: 1, target: nil, held: "")
    case .restructured(let count, let target, let held): hold = .restructured(count: count + 1, target: target, held: held)
    case .aimed(let target, let held): hold = .restructured(count: 1, target: target, held: held)
    }
    Task {
      let landing = await work()
      guard case .restructured(let count, let waiting, let held) = hold else { return }
      let target = landing.map { Target(id: $0.id, at: $0.at, x: nil, below: false) } ?? waiting
      if count > 1 {
        hold = .restructured(count: count - 1, target: target, held: held)
      } else if let target {
        hold = .aimed(target, held: held)
        land()
      } else {
        hold = .free
        release(held)
      }
    }
  }

  /// Types what was held into the block being edited, once no structural intent is still to land.
  private func release(_ held: String) {
    guard !held.isEmpty, let active else { return }
    active.insertText(held)
  }

  private func previous(_ id: String, text: Bool = true) -> Line? {
    guard let index = places[id] else { return nil }
    return lines[..<index].last { !text || Self.shape(row($0.id)) == .text }
  }

  private func next(_ id: String) -> Line? {
    guard let index = places[id] else { return nil }
    return lines[(index + 1)...].first { Self.shape(row($0.id)) == .text }
  }

  /// The block before `id` in its own order: what an insert before it is placed after.
  private func sibling(before id: String) -> String? {
    guard let line = line(id) else { return nil }
    let order = line.parent.flatMap { content.nested[$0] } ?? content.lines.filter { $0.parent == nil }.map(\.id)
    guard let at = order.firstIndex(of: id), at > 0 else { return nil }
    return order[at - 1]
  }

  // MARK: Keys

  var commands: [UIKeyCommand] {
    let list: [(String, UIKeyModifierFlags, Selector, String)] = [
      ("b", .command, #selector(bold), "Bold"),
      ("i", .command, #selector(italic), "Italic"),
      ("u", .command, #selector(underline), "Underline"),
      ("x", [.command, .shift], #selector(strike), "Strikethrough"),
      ("e", .command, #selector(code), "Code"),
      ("k", .command, #selector(link), "Link"),
      ("\t", [], #selector(indent), "Indent"),
      ("\t", .shift, #selector(outdent), "Outdent"),
    ]
    return list.map { input, flags, action, title in
      let command = UIKeyCommand(title: title, action: action, input: input, modifierFlags: flags)
      command.wantsPriorityOverSystemBehavior = true
      return command
    }
  }

  @objc private func bold() { format(.mark("bold")) }
  @objc private func italic() { format(.mark("italic")) }
  @objc private func underline() { format(.mark("underline")) }
  @objc private func strike() { format(.mark("strike")) }
  @objc private func code() { format(.mark("code")) }
  @objc private func link() { format(.link) }
  @objc private func indent() { format(.indent) }
  @objc private func outdent() { format(.outdent) }

  /// A key the input does not decide: the slash menu's, and the arrows at a block's edges.
  func press(_ key: UIKey, in input: BlockTextView) -> Bool {
    let shift = key.modifierFlags.contains(.shift)
    let plain = key.modifierFlags.subtracting([.numericPad]).isEmpty
    if slashAt != nil, !formatting.matches.isEmpty {
      switch key.keyCode {
      case .keyboardUpArrow:
        formatting.highlighted = (formatting.highlighted + formatting.matches.count - 1) % formatting.matches.count
        return true
      case .keyboardDownArrow:
        formatting.highlighted = (formatting.highlighted + 1) % formatting.matches.count
        return true
      case .keyboardEscape:
        dismissedSlash = slashAt
        hideSlash()
        return true
      default: break
      }
    }
    let caret = input.selectedRange
    let x = input.selectedTextRange.map { input.caretRect(for: $0.end).midX }
    switch key.keyCode {
    case .keyboardUpArrow where shift && input.edge(last: false) && caret.length == 0:
      select([previous(input.id, text: false)?.id, input.id].compactMap { $0 })
      return true
    case .keyboardDownArrow where shift && input.edge(last: true) && caret.length == 0:
      let after = places[input.id].flatMap { lines.indices.contains($0 + 1) ? lines[$0 + 1].id : nil }
      select([input.id, after].compactMap { $0 })
      return true
    case .keyboardUpArrow where plain && input.edge(last: false):
      guard let line = previous(input.id) else { return false }
      focus(line.id, at: 0, x: x, below: false)
      return true
    case .keyboardDownArrow where plain && input.edge(last: true):
      guard let line = next(input.id) else { return false }
      focus(line.id, at: 0, x: x, below: true)
      return true
    case .keyboardLeftArrow where plain && caret == NSRange(location: 0, length: 0):
      guard let line = previous(input.id) else { return false }
      focus(line.id, at: Int.max)
      return true
    case .keyboardRightArrow where plain && caret.length == 0 && caret.location == (input.text as NSString).length:
      guard let line = next(input.id) else { return false }
      focus(line.id, at: 0)
      return true
    case .keyboardEscape:
      select([input.id])
      return true
    default:
      return false
    }
  }

  // MARK: Typing

  func textViewDidBeginEditing(_ textView: UITextView) {
    guard let input = textView as? BlockTextView else { return }
    raised = nil
    active = input
    armed = [:]
    formatting.act = { [weak self] act in self?.format(act) }
    update(input)
    (input.superview?.superview as? TextCell)?.refresh()
  }

  func textViewDidEndEditing(_ textView: UITextView) {
    (textView.superview?.superview as? TextCell)?.refresh()
    if active === textView { hideSlash() }
  }

  func textView(_ textView: UITextView, shouldChangeTextIn range: NSRange, replacementText text: String) -> Bool {
    guard let input = textView as? BlockTextView, let row = row(input.id) else { return true }
    if !hold.free {
      hold = hold.plus(text)
      return false
    }
    if text == "\n", slashAt != nil, formatting.matches.indices.contains(formatting.highlighted) {
      choose(formatting.matches[formatting.highlighted])
      return false
    }
    if text == "\t" {
      format(.indent)
      return false
    }
    if row.type != "codeBlock", text.contains("\n") {
      if text == "\n" {
        enter(input, range)
      } else {
        paste(lines: text.components(separatedBy: .newlines), into: input, range)
      }
      return false
    }
    typed = NSRange(location: range.location, length: (text as NSString).length)
    if !armed.isEmpty {
      var attributes = input.typingAttributes
      let marks = ((attributes[.marks] as? Marks)?.values ?? [:]).merging(armed) { $1 }
      attributes = Typeset.attributes(marks, row.type, row.props)
      input.typingAttributes = attributes
    }
    return true
  }

  func textViewDidChange(_ textView: UITextView) {
    guard let input = textView as? BlockTextView, let row = row(input.id) else { return }
    let text = Self.owned(input.text ?? "")
    let base = Self.owned(input.base)
    input.base = text
    if input.markedTextRange == nil || base != text {
      content.type(input.id, base: base, text: text)
    }
    if let typed, !armed.isEmpty, typed.length > 0, !content.sealed {
      for (key, value) in armed.sorted(by: { $0.key < $1.key }) {
        content.mark(
          input.id, from: typed.location, to: typed.location + typed.length, key: key, value: value,
          base: text)
      }
    }
    typed = nil
    (input.superview?.superview as? TextCell)?.changed()
    if row.type == "paragraph", input.selectedRange.length == 0, let shortcut = Self.shortcut(text, input.selectedRange.location) {
      content.post("blocks:convert", [
        "id": .string(input.id), "type": .string(shortcut.kind.type),
        "props": .object(shortcut.kind.props(keeping: row.props)), "strip": .string(shortcut.strip),
      ])
      if shortcut.kind.type == "divider" { after(divider: input.id) }
    }
    update(input)
  }

  func textViewDidChangeSelection(_ textView: UITextView) {
    guard let input = textView as? BlockTextView, input === active else { return }
    if typed == nil { armed = [:] }
    update(input)
  }

  /// A markdown shortcut typed at a paragraph's start, just as its last character was typed.
  private static func shortcut(_ text: String, _ caret: Int) -> (kind: Kind, strip: String)? {
    let shortcuts: [(String, String)] = [
      ("# ", "h1"), ("## ", "h2"), ("### ", "h3"), ("- ", "bullet"), ("* ", "bullet"), ("1. ", "numbered"),
      ("[] ", "todo"), ("[ ] ", "todo"), ("> ", "quote"), ("```", "code"), ("---", "divider"),
    ]
    for (prefix, id) in shortcuts where text.hasPrefix(prefix) && caret == (prefix as NSString).length {
      if let kind = Kind.all.first(where: { $0.id == id }) { return (kind, prefix) }
    }
    return nil
  }

  /// The bar's state and the slash menu, as the caret in `input` now stands.
  private func update(_ input: BlockTextView) {
    guard let row = row(input.id) else { return }
    let kind = Kind.of(row.type, row.props)
    if formatting.kind != kind { formatting.kind = kind }
    let marks = Set(selected(input).keys).union(armed.keys)
    if formatting.marks != marks { formatting.marks = marks }
    if armed.isEmpty { input.typingAttributes = typing(input, row) }
    updateSlash(input)
  }

  /// The marks every character of the selection carries, or those around the caret.
  private func selected(_ input: BlockTextView) -> [String: JSON] {
    let range = input.selectedRange
    let storage = input.textStorage
    guard storage.length > 0 else { return [:] }
    if range.length == 0 {
      let at = max(0, min(range.location - 1, storage.length - 1))
      return (storage.attribute(.marks, at: at, effectiveRange: nil) as? Marks)?.values ?? [:]
    }
    var common: [String: JSON]?
    storage.enumerateAttribute(.marks, in: range) { value, _, _ in
      let marks = (value as? Marks)?.values ?? [:]
      common = common.map { $0.filter { marks[$0.key] == $0.value } } ?? marks
    }
    return common ?? [:]
  }

  /// What a character typed at the caret shows until its row lands: a mark it is strictly inside,
  /// as `typed` in `demos/notes/lib/rich.ts` gives it.
  private func typing(_ input: BlockTextView, _ row: BlockRow) -> [NSAttributedString.Key: Any] {
    let storage = input.textStorage
    let at = input.selectedRange.location
    guard at > 0, at < storage.length else { return Typeset.attributes([:], row.type, row.props) }
    let before = (storage.attribute(.marks, at: at - 1, effectiveRange: nil) as? Marks)?.values ?? [:]
    let after = (storage.attribute(.marks, at: at, effectiveRange: nil) as? Marks)?.values ?? [:]
    return Typeset.attributes(before.filter { after[$0.key] == $0.value }, row.type, row.props)
  }

  /// Types `text` at the caret of the block being edited, else at the end of the last block, the
  /// head the lead field shows when no other holds text, through its input; a key that arrives
  /// before the caret lands is held and typed there.
  private func keyboard(_ text: String) {
    if !hold.free {
      hold = hold.plus(text)
      return
    }
    if active == nil {
      if let last = lines.last(where: { Self.shape(row($0.id)) == .text }) {
        focus(last.id, at: Int.max)
      } else if let head = content.head, let shown = content.leadShown?(head)?.text ?? row(head)?.content.text {
        let end = (shown as NSString).length
        hold = .aimed(Target(id: head, at: end, x: nil, below: false), held: text)
        land()
        return
      }
    }
    guard let active else {
      hold = hold.plus(text)
      return
    }
    if text == "\n" {
      enter(active, active.selectedRange)
    } else {
      active.insertText(text)
    }
  }

  // MARK: Shape

  private func enter(_ input: BlockTextView, _ range: NSRange) {
    guard let row = row(input.id), let line = line(input.id) else { return }
    let id = input.id
    if range.length > 0 {
      input.textStorage.replaceCharacters(in: range, with: "")
      textViewDidChange(input)
    }
    let at = range.location
    let length = (input.text as NSString).length
    let list = ["bulletListItem", "numberedListItem", "checkListItem", "toggleListItem"].contains(row.type)
    if length == 0, list {
      if line.depth > 0 {
        content.post("blocks:outdent", ["id": .string(id)])
      } else {
        content.post("blocks:set", [
          "id": .string(id), "type": .string("paragraph"), "props": .object(Kind.all[0].props(keeping: row.props)),
        ])
      }
      return
    }
    if at == 0, length > 0 {
      let after = sibling(before: id)
      restructure { [content] in
        await content.send("blocks:insert", [
          "space": .string(content.space), "page": .string(content.page), "parent": line.parent.map(JSON.string) ?? .null,
          "after": after.map(JSON.string) ?? .null, "type": .string("paragraph"), "props": .object(Typeset.base),
          "text": .string(""),
        ])
        return (id, 0)
      }
      return
    }
    let next: (type: String, props: [String: JSON])
    if list {
      var props = row.props
      if row.type == "checkListItem" { props["checked"] = .bool(false) }
      props["start"] = nil
      next = (row.type, props)
    } else {
      next = ("paragraph", Kind.all[0].props(keeping: row.props))
    }
    let rich = shown(input)
    let base = rich.text
    let tail = Typeset.tail(rich, from: at)
    restructure { [content] in
      guard
        let made = await content.send("blocks:split", [
          "id": .string(id), "at": .number(Double(at)),
          "next": .object(["type": .string(next.type), "props": .object(next.props)]),
          "base": .string(base),
        ])
      else { return nil }
      if !tail.marks.isEmpty, !content.sealed { content.post("blocks:edit", ["id": .string(made), "content": tail.json]) }
      return (made, 0)
    }
  }

  /// Enter at the UTF-16 offset `at` of the head, which the lead field shows as `rich`: the head
  /// keeps the text before it, a new paragraph after it the rest, and the caret moves there.
  private func enter(head at: Int, _ rich: Rich) {
    guard let id = content.head, let row = row(id) else { return }
    let props = Kind.all[0].props(keeping: row.props)
    let tail = Typeset.tail(rich, from: at)
    restructure { [content] in
      guard
        let made = await content.send("blocks:split", [
          "id": .string(id), "at": .number(Double(at)),
          "next": .object(["type": .string("paragraph"), "props": .object(props)]),
          "base": .string(rich.text),
        ])
      else { return (id, at) }
      if !tail.marks.isEmpty, !content.sealed { content.post("blocks:edit", ["id": .string(made), "content": tail.json]) }
      return (made, 0)
    }
  }

  /// The input showing `id`: the one being edited, or a visible cell's.
  private func field(_ id: String) -> BlockTextView? {
    if let active, active.id == id { return active }
    for case let cell as TextCell in collection.visibleCells where cell.input.id == id { return cell.input }
    return nil
  }

  /// The rich text an input shows, its marks read from what it draws.
  private func shown(_ input: BlockTextView) -> Rich {
    let storage = input.textStorage
    let text = Self.owned(storage.string)
    var marks: [Mark] = []
    var scalar = 0
    storage.enumerateAttribute(.marks, in: NSRange(location: 0, length: storage.length)) { value, range, _ in
      let run = (text as NSString).substring(with: range).unicodeScalars.count
      for (key, value) in (value as? Marks)?.values ?? [:] {
        marks.append(Mark(from: scalar, to: scalar + run, key: key, value: value))
      }
      scalar += run
    }
    return Rich(text: text, marks: marks)
  }

  /// Backspace at a block's start: a block not of text becomes text, else it joins the one before.
  func backspace(_ input: BlockTextView) -> Bool {
    guard !hold.restructured, let row = row(input.id) else { return hold.restructured }
    let id = input.id
    if row.type != "paragraph" {
      content.post("blocks:set", [
        "id": .string(id), "type": .string("paragraph"), "props": .object(Kind.all[0].props(keeping: row.props)),
      ])
      return true
    }
    guard let index = places[id] else { return true }
    guard index > 0 else {
      guard let head = content.head, let text = self.row(head)?.content.text else { return true }
      let caret = ((content.leadShown?(head)?.text ?? text) as NSString).length
      restructure { [content] in
        await content.send("blocks:merge", ["id": .string(id), "into": .string(head)])
        return (head, caret)
      }
      return true
    }
    let before = lines[index - 1]
    switch Self.shape(self.row(before.id)) {
    case .rule:
      content.post("blocks:remove", ["ids": .array([.string(before.id)])])
    case .media:
      select([before.id])
    case .text:
      let caret = ((self.row(before.id)?.content.text ?? "") as NSString).length
      restructure { [content] in
        await content.send("blocks:merge", ["id": .string(id), "into": .string(before.id)])
        return (before.id, caret)
      }
    }
    return true
  }

  /// A paste of several lines: the first joins the block, each other becomes a paragraph after it.
  private func paste(lines pasted: [String], into input: BlockTextView, _ range: NSRange) {
    guard let first = pasted.first, let line = line(input.id) else { return }
    input.textStorage.replaceCharacters(in: range, with: first)
    textViewDidChange(input)
    let id = input.id
    restructure { [content] in
      var after = id
      for text in pasted.dropFirst() {
        guard
          let made = await content.send("blocks:insert", [
            "space": .string(content.space), "page": .string(content.page), "parent": line.parent.map(JSON.string) ?? .null,
            "after": .string(after), "type": .string("paragraph"), "props": .object(Typeset.base), "text": .string(text),
          ])
        else { return nil }
        after = made
      }
      return (after, Int.max)
    }
  }

  /// A divider just made from `id`: a paragraph follows it for the caret.
  private func after(divider id: String) {
    let parent = line(id)?.parent
    restructure { [content] in
      guard
        let made = await content.send("blocks:insert", [
          "space": .string(content.space), "page": .string(content.page), "parent": parent.map(JSON.string) ?? .null,
          "after": .string(id), "type": .string("paragraph"), "props": .object(Typeset.base), "text": .string(""),
        ])
      else { return nil }
      return (made, 0)
    }
  }

  func check(_ id: String) {
    guard let row = row(id) else { return }
    var props = row.props
    props["checked"] = .bool(row.props["checked"] != .bool(true))
    content.post("blocks:set", ["id": .string(id), "type": .string(row.type), "props": .object(props)])
    UISelectionFeedbackGenerator().selectionChanged()
  }

  func fold(_ id: String) {
    content.fold(id)
  }

  @objc private func tappedBelow(_ gesture: UITapGestureRecognizer) {
    guard !selecting, content.whole else { return }
    if let last = lines.last, last.parent == nil, Self.shape(row(last.id)) == .text, row(last.id)?.content.text.isEmpty == true {
      return focus(last.id, at: 0)
    }
    append()
  }

  /// A paragraph after the body's last top-level block, the caret in it.
  private func append() {
    let after = lines.last { $0.parent == nil }?.id
    restructure { [content] in
      guard
        let made = await content.send("blocks:insert", [
          "space": .string(content.space), "page": .string(content.page), "parent": .null, "after": after.map(JSON.string) ?? .null,
          "type": .string("paragraph"), "props": .object(Typeset.base), "text": .string(""),
        ])
      else { return nil }
      return (made, 0)
    }
  }

  func gestureRecognizer(_ gesture: UIGestureRecognizer, shouldReceive touch: UITouch) -> Bool {
    let at = touch.location(in: collection)
    return collection.indexPathForItem(at: at) == nil && headerView?.frame.contains(at) != true
  }

  // MARK: Toolbar

  private func format(_ act: Toolbar.Act) {
    if case .select = act { return select([active?.id].compactMap { $0 }) }
    if case .done = act {
      view.window?.endEditing(true)
      return
    }
    guard let input = active, let row = row(input.id) else { return }
    let id = input.id
    switch act {
    case .mark(let key):
      let range = input.selectedRange
      let on = selected(input)[key] == nil && armed[key] == nil
      if range.length == 0 {
        if on { armed[key] = .bool(true) } else { armed[key] = nil }
        update(input)
        return
      }
      content.mark(
        id, from: range.location, to: range.location + range.length, key: key,
        value: on ? .bool(true) : .null, base: Self.owned(input.text ?? ""))
    case .link:
      let range = input.selectedRange
      guard range.length > 0 else { return }
      let base = Self.owned(input.text ?? "")
      let alert = UIAlertController(title: "Link", message: nil, preferredStyle: .alert)
      alert.addTextField { field in
        field.placeholder = "https://"
        field.keyboardType = .URL
        field.text = self.selected(input)["link"]?.string
      }
      alert.addAction(UIAlertAction(title: "Remove", style: .destructive) { [content] _ in
        content.mark(id, from: range.location, to: range.location + range.length, key: "link", value: .null, base: base)
      })
      alert.addAction(UIAlertAction(title: "Cancel", style: .cancel))
      alert.addAction(UIAlertAction(title: "Save", style: .default) { [content] _ in
        guard let address = alert.textFields?.first?.text, !address.isEmpty else { return }
        content.mark(
          id, from: range.location, to: range.location + range.length, key: "link", value: .string(address),
          base: base)
      })
      present(alert, animated: true)
    case .turn(let kind):
      turn(id, row, into: kind)
    case .indent:
      content.post("blocks:indent", ["id": .string(id)])
    case .outdent:
      content.post("blocks:outdent", ["id": .string(id)])
    case .select, .done:
      break
    }
  }

  private func turn(_ id: String, _ row: BlockRow, into kind: Kind) {
    if kind.type == "divider" {
      let parent = line(id)?.parent
      restructure { [content] in
        guard
          let rule = await content.send("blocks:insert", [
            "space": .string(content.space), "page": .string(content.page), "parent": parent.map(JSON.string) ?? .null,
            "after": .string(id), "type": .string("divider"), "props": .object([:]), "text": .string(""),
          ]),
          let made = await content.send("blocks:insert", [
            "space": .string(content.space), "page": .string(content.page), "parent": parent.map(JSON.string) ?? .null,
            "after": .string(rule), "type": .string("paragraph"), "props": .object(Typeset.base), "text": .string(""),
          ])
        else { return nil }
        return (made, 0)
      }
      return
    }
    content.post("blocks:set", ["id": .string(id), "type": .string(kind.type), "props": .object(kind.props(keeping: row.props))])
  }

  func textView(_ textView: UITextView, editMenuForTextIn range: NSRange, suggestedActions: [UIMenuElement]) -> UIMenu? {
    guard range.length > 0 else { return UIMenu(children: suggestedActions) }
    let marks: [(String, String, String)] = [
      ("bold", "Bold", "bold"), ("italic", "Italic", "italic"), ("underline", "Underline", "underline"),
      ("strike", "Strikethrough", "strikethrough"), ("code", "Code", "chevron.left.forwardslash.chevron.right"),
    ]
    let format = UIMenu(
      title: "Format", image: UIImage(systemName: "bold.italic.underline"),
      children: marks.map { key, title, symbol in
        UIAction(title: title, image: UIImage(systemName: symbol)) { [weak self] _ in self?.format(.mark(key)) }
      } + [UIAction(title: "Link…", image: UIImage(systemName: "link")) { [weak self] _ in self?.format(.link) }])
    return UIMenu(children: suggestedActions + [format])
  }

  // MARK: Slash

  /// Where the slash command the caret ends in `text` starts: a `/` at the start or after a space,
  /// with no space between it and the caret.
  static func slashCommand(_ text: NSString, caret: NSRange) -> Int? {
    guard caret.length == 0 else { return nil }
    var at = caret.location - 1
    while at >= 0, caret.location - at <= 24 {
      let character = text.character(at: at)
      if character == 0x2F { return at == 0 || text.character(at: at - 1) == 0x20 ? at : nil }
      if character == 0x20 || character == 0x0A { return nil }
      at -= 1
    }
    return nil
  }

  private func updateSlash(_ input: BlockTextView) {
    let caret = input.selectedRange
    let text = input.text as NSString
    let found = Self.slashCommand(text, caret: caret)
    guard let found, found != dismissedSlash else {
      if found == nil { dismissedSlash = nil }
      return hideSlash()
    }
    let query = text.substring(with: NSRange(location: found + 1, length: caret.location - found - 1))
    let matches = Kind.matching(query)
    guard !matches.isEmpty else { return hideSlash() }
    slashAt = found
    if formatting.matches != matches {
      formatting.matches = matches
      formatting.highlighted = 0
    }
  }

  private func hideSlash() {
    slashAt = nil
    formatting.matches = []
  }

  /// A slash command chosen: the typed command leaves the text and the block becomes `kind`.
  private func choose(_ kind: Kind) {
    guard let input = active, let at = slashAt, let row = row(input.id) else { return }
    let end = input.selectedRange.location
    let command = NSRange(location: at, length: end - at)
    hideSlash()
    let typed = (input.text as NSString).substring(with: command)
    if at == 0, kind.text {
      content.post("blocks:convert", [
        "id": .string(input.id), "type": .string(kind.type), "props": .object(kind.props(keeping: row.props)),
        "strip": .string(typed),
      ])
      return
    }
    // A command typed mid-line takes the space that set it off with it.
    let spaced = at > 0 && (input.text as NSString).character(at: at - 1) == 0x20
    let removed = spaced ? NSRange(location: at - 1, length: command.length + 1) : command
    input.textStorage.replaceCharacters(in: removed, with: "")
    input.selectedRange = NSRange(location: removed.location, length: 0)
    textViewDidChange(input)
    chosen(input.id, row, kind, text: input.text ?? "")
  }

  /// What a slash command does once its command left the block `id`, which now reads `text`.
  private func chosen(_ id: String, _ row: BlockRow, _ kind: Kind, text: String) {
    if kind == .image, content.sealed {
      content.fail("Images in a sealed space are not stored on this device yet.")
    } else if kind == .image {
      placing = (id, line(id)?.parent)
      let picker = UIImagePickerController()
      picker.sourceType = .photoLibrary
      picker.mediaTypes = [UTType.image.identifier]
      picker.delegate = self
      present(picker, animated: true)
    } else if kind.type == "divider", text.isEmpty {
      content.post("blocks:set", ["id": .string(id), "type": .string("divider"), "props": .object([:])])
      after(divider: id)
    } else {
      turn(id, row, into: kind)
    }
  }

  /// A slash command chosen on the lead field's second line, the head (`Lead`), whose `command`
  /// stood at `at` and is still in its text when `at` is 0, as in a block. A kind other than a
  /// paragraph takes the head out of the lead field, and the caret follows it into the list.
  private func chose(head id: String, _ kind: Kind, at: Int, command: String, text: String) {
    guard let row = row(id) else { return }
    if at == 0, kind.text, kind != .image {
      content.post("blocks:convert", [
        "id": .string(id), "type": .string(kind.type), "props": .object(kind.props(keeping: row.props)),
        "strip": .string(command),
      ])
    } else {
      chosen(id, row, kind, text: text)
    }
    if kind.text, kind != .image, kind.type != "paragraph" { raised = (id, at) }
  }

  // MARK: Images

  /// The UIKit picker rather than PHPicker: linking PhotosUI adds about 260 system images to every launch.
  func imagePickerController(
    _ picker: UIImagePickerController, didFinishPickingMediaWithInfo info: [UIImagePickerController.InfoKey: Any]
  ) {
    picker.dismiss(animated: true)
    guard let (after, parent) = placing, let url = info[.imageURL] as? URL, let data = try? Data(contentsOf: url)
    else { return }
    placing = nil
    let kind = UTType(filenameExtension: url.pathExtension) ?? .image
    Task.detached { [weak self] in
      guard let picture = Picture(data, kind, "Image") else { return }
      await self?.place(picture, after: after, parent: parent)
    }
  }

  /// Stores the picked image on this device and places its block after `after`, offline or online.
  private func place(_ picture: Picture, after: String, parent: String?) {
    content.post("local/attachments:image", [
      "bytes": .object(["$bytes": .string(picture.data.base64EncodedString())]),
      "contentType": .string(picture.type), "space": .string(content.space), "page": .string(content.page), "name": .string(picture.name),
      "token": .string(UUID().uuidString.lowercased()), "parent": parent.map(JSON.string) ?? .null, "after": .string(after),
      "width": .number(picture.width), "height": .number(picture.height),
    ])
  }

  // MARK: Selecting

  /// Selects whole blocks: the editor leaves the text, and the selection bar acts on them.
  private func select(_ ids: [String]) {
    guard !ids.isEmpty else { return }
    if !selecting {
      picking.count = 0
      view.window?.endEditing(true)
      collection.isEditing = true
      collection.allowsSelection = true
      for case let cell as TextCell in collection.visibleCells { cell.input.isUserInteractionEnabled = false }
      becomeFirstResponder()
    }
    for id in ids {
      if let index = places[id] {
        collection.selectItem(at: IndexPath(item: index, section: 0), animated: false, scrollPosition: [])
      }
    }
    picking.count = collection.indexPathsForSelectedItems?.count ?? 0
  }

  private func endSelecting() {
    guard selecting else { return }
    picking.count = nil
    for path in collection.indexPathsForSelectedItems ?? [] { collection.deselectItem(at: path, animated: false) }
    collection.isEditing = false
    collection.allowsSelection = false
    for case let cell as TextCell in collection.visibleCells { cell.input.isUserInteractionEnabled = true }
    resignFirstResponder()
  }

  override var canBecomeFirstResponder: Bool { selecting }

  override var keyCommands: [UIKeyCommand]? {
    guard selecting else { return nil }
    return [
      UIKeyCommand(input: UIKeyCommand.inputEscape, modifierFlags: [], action: #selector(stopSelecting)),
      UIKeyCommand(input: UIKeyCommand.inputDelete, modifierFlags: [], action: #selector(deleteSelected)),
      UIKeyCommand(input: "\u{8}", modifierFlags: [], action: #selector(deleteSelected)),
      UIKeyCommand(input: UIKeyCommand.inputUpArrow, modifierFlags: .shift, action: #selector(extendUp)),
      UIKeyCommand(input: UIKeyCommand.inputDownArrow, modifierFlags: .shift, action: #selector(extendDown)),
    ]
  }

  @objc private func stopSelecting() { endSelecting() }
  @objc private func deleteSelected() { pick(.delete) }
  @objc private func extendUp() { extend(-1) }
  @objc private func extendDown() { extend(1) }

  override func copy(_ sender: Any?) { pick(.copy) }
  override func cut(_ sender: Any?) { pick(.cut) }
  override func paste(_ sender: Any?) { pick(.paste) }

  private func extend(_ step: Int) {
    let indices = (collection.indexPathsForSelectedItems ?? []).map(\.item).sorted()
    guard let edge = step < 0 ? indices.first : indices.last, lines.indices.contains(edge + step) else { return }
    select([lines[edge + step].id])
  }

  func collectionView(_ collectionView: UICollectionView, didSelectItemAt indexPath: IndexPath) {
    picking.count = collectionView.indexPathsForSelectedItems?.count ?? 0
  }

  func collectionView(_ collectionView: UICollectionView, didDeselectItemAt indexPath: IndexPath) {
    picking.count = collectionView.indexPathsForSelectedItems?.count ?? 0
  }

  func collectionView(_ collectionView: UICollectionView, shouldBeginMultipleSelectionInteractionAt indexPath: IndexPath) -> Bool {
    true
  }

  func collectionView(_ collectionView: UICollectionView, didBeginMultipleSelectionInteractionAt indexPath: IndexPath) {
    if !selecting, let id = line(at: indexPath)?.id { select([id]) }
  }

  /// The selected blocks in order, without those beneath another selected one.
  private var picked: [String] {
    let ids = Set((collection.indexPathsForSelectedItems ?? []).compactMap { line(at: $0)?.id })
    return lines.filter { line in
      guard ids.contains(line.id) else { return false }
      var parent = line.parent
      while let id = parent {
        if ids.contains(id) { return false }
        parent = self.line(id)?.parent
      }
      return true
    }.map(\.id)
  }

  private func pick(_ act: Selection.Act) {
    let ids = picked
    switch act {
    case .copy:
      copy(ids)
    case .cut:
      copy(ids)
      remove(ids)
    case .delete:
      remove(ids)
    case .paste:
      if let last = ids.last { _ = pasteBlocks(after: last) }
    case .turn(let kind):
      for id in ids where Self.shape(row(id)) == .text {
        if let row = row(id) { turn(id, row, into: kind) }
      }
    case .done:
      endSelecting()
    }
  }

  private func remove(_ ids: [String]) {
    guard !ids.isEmpty else { return }
    content.post("blocks:remove", ["ids": .array(ids.map(JSON.string))])
    endSelecting()
  }

  /// The blocks and every block beneath them, as plain text and as blocks this editor pastes.
  private func copy(_ ids: [String]) {
    var items: [JSON] = []
    var text: [String] = []
    func walk(_ id: String, _ depth: Int) {
      guard let row = row(id) else { return }
      var item: [String: JSON] = [
        "type": .string(row.type), "props": .object(row.props), "content": row.content.json,
        "depth": .number(Double(depth)),
      ]
      if let table = row.table { item["table"] = table }
      items.append(.object(item))
      text.append(String(repeating: "  ", count: depth) + row.content.text)
      for child in content.nested[id] ?? [] { walk(child, depth + 1) }
    }
    for id in ids { walk(id, 0) }
    guard let data = try? JSONEncoder().encode(JSON.array(items)) else { return }
    UIPasteboard.general.setItems([
      [UTType.utf8PlainText.identifier: text.joined(separator: "\n"), Self.blocksType: data]
    ])
  }

  /// Pastes blocks this editor copied after `id`, nested as they were; false when the pasteboard
  /// holds none.
  @discardableResult
  func pasteBlocks(after id: String) -> Bool {
    guard let data = UIPasteboard.general.data(forPasteboardType: Self.blocksType),
      case .array(let items)? = try? JSONDecoder().decode(JSON.self, from: data), let line = line(id)
    else { return false }
    restructure { [content] in
      var parents: [String?] = [line.parent]
      var last: [String: String] = [:]
      var landing: String?
      for item in items {
        guard case .string(let type)? = item["type"] else { continue }
        let depth = min(Int(item["depth"]?.number ?? 0), parents.count - 1)
        let parent = parents[depth]
        let slot = parent ?? ""
        let after = last[slot] ?? (depth == 0 ? id : nil)
        let text = item["content"]?["text"]?.string ?? ""
        var insert: [String: JSON] = [
          "space": .string(content.space), "page": .string(content.page), "parent": parent.map(JSON.string) ?? .null,
          "after": after.map(JSON.string) ?? .null, "type": .string(type),
          "props": item["props"] ?? .object([:]), "text": .string(text),
        ]
        let marks: [JSON]
        if case .array(let held)? = item["content"]?["marks"] { marks = held } else { marks = [] }
        if content.sealed { insert["marks"] = .array(marks) }
        guard let made = await content.send("blocks:insert", insert) else { continue }
        if !content.sealed, !marks.isEmpty {
          content.post("blocks:edit", ["id": .string(made), "content": .object(["text": .string(text), "marks": .array(marks)])])
        }
        last[slot] = made
        parents = Array(parents.prefix(depth + 1)) + [made]
        landing = made
      }
      return landing.map { ($0, Int.max) }
    }
    endSelecting()
    return true
  }

  // MARK: Drag

  func collectionView(_ collectionView: UICollectionView, itemsForBeginning session: UIDragSession, at indexPath: IndexPath) -> [UIDragItem] {
    guard let id = line(at: indexPath)?.id, let cell = collectionView.cellForItem(at: indexPath) else { return [] }
    if !selecting, let cell = cell as? TextCell {
      let point = session.location(in: cell.contentView)
      guard point.x < cell.input.frame.minX else { return [] }
    }
    let item = UIDragItem(itemProvider: NSItemProvider(object: (row(id)?.content.text ?? "") as NSString))
    item.localObject = id
    return [item]
  }

  func collectionView(_ collectionView: UICollectionView, dragPreviewParametersForItemAt indexPath: IndexPath) -> UIDragPreviewParameters? {
    let parameters = UIDragPreviewParameters()
    if let cell = collectionView.cellForItem(at: indexPath) {
      parameters.visiblePath = UIBezierPath(roundedRect: cell.bounds.insetBy(dx: 8, dy: 0), cornerRadius: 10)
    }
    return parameters
  }

  func collectionView(_ collectionView: UICollectionView, dropSessionDidUpdate session: UIDropSession, withDestinationIndexPath destinationIndexPath: IndexPath?) -> UICollectionViewDropProposal {
    session.localDragSession == nil
      ? UICollectionViewDropProposal(operation: .cancel)
      : UICollectionViewDropProposal(operation: .move, intent: .insertAtDestinationIndexPath)
  }

  /// A block dropped between two lines: the first child of the line above when that line's
  /// children follow it, else after it beside it, or first with nothing above; as Android's
  /// editor places a drop. A drop among its own children moves nothing.
  func collectionView(_ collectionView: UICollectionView, performDropWith coordinator: UICollectionViewDropCoordinator) {
    guard let destination = coordinator.destinationIndexPath, let item = coordinator.items.first,
      let id = item.dragItem.localObject as? String, let from = places[id], destination.item != from
    else { return }
    let rest = lines.filter { $0.id != id }
    let at = min(destination.item, rest.count)
    let above = at > 0 ? rest[at - 1] : nil
    let below = at < rest.count ? rest[at] : nil
    let (parent, after): (String?, String?) =
      if let above, below?.parent == above.id { (above.id, nil) } else { (above?.parent, above?.id) }
    var up = parent
    while let next = up {
      if next == id { return }
      up = line(next)?.parent
    }
    dropped = true
    coordinator.drop(item.dragItem, toItemAt: destination)
    content.post("blocks:move", [
      "id": .string(id), "parent": parent.map(JSON.string) ?? .null, "after": after.map(JSON.string) ?? .null,
    ])
    UIImpactFeedbackGenerator(style: .medium).impactOccurred()
  }

  // MARK: Measure

  /// A key went down: the keystroke's main-thread time runs from here.
  func pressed() {
    if keyAt == nil { keyAt = .now }
  }

  /// Times each keystroke on the main thread: from the input asking to change to the end of the
  /// run loop turn that drew it.
  private func watchKeystrokes() {
    let observer = CFRunLoopObserverCreateWithHandler(nil, CFRunLoopActivity.beforeWaiting.rawValue, true, Int.max) {
      [weak self] _, _ in
      MainActor.assumeIsolated {
        guard let self, let started = self.keyAt else { return }
        self.keyAt = nil
        self.perf.record(.keypress, since: started)
      }
    }
    CFRunLoopAddObserver(CFRunLoopGetMain(), observer, .commonModes)
    self.observer = observer
  }

  deinit {
    if let observer { CFRunLoopRemoveObserver(CFRunLoopGetMain(), observer, .commonModes) }
  }
}

/// A picked image as the block stores it: bytes every editor shows (JPEG, PNG, GIF or WebP as
/// picked, anything else such as HEIC as JPEG) and its upright size in pixels.
struct Picture: Sendable {
  let data: Data
  let type: String
  let name: String
  let width: Double
  let height: Double

  init?(_ picked: Data, _ kind: UTType, _ name: String) {
    let kept: [UTType] = [.jpeg, .png, .gif, .webP]
    let shown = kept.first { kind.conforms(to: $0) }
    guard let data = shown == nil ? UIImage(data: picked)?.jpegData(compressionQuality: 0.85) : picked,
      let source = CGImageSourceCreateWithData(data as CFData, nil),
      let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
      let width = properties[kCGImagePropertyPixelWidth] as? Double,
      let height = properties[kCGImagePropertyPixelHeight] as? Double
    else { return nil }
    let turned = ((properties[kCGImagePropertyOrientation] as? Int) ?? 1) >= 5
    let type = shown ?? .jpeg
    self.data = data
    self.type = type.preferredMIMEType ?? "image/jpeg"
    self.name = "\(name).\(type.preferredFilenameExtension ?? "jpg")"
    self.width = turned ? height : width
    self.height = turned ? width : height
  }
}
