import UIKit

/// A block's text input: the platform's own, so selection, the keyboard, autocorrect, dictation and
/// accessibility are the system's. The keys that move between blocks or change their shape go to
/// the editor; every other key is the input's.
final class BlockTextView: UITextView {
  var id = ""
  /// The text the input showed before its latest change: the base of the keystroke it writes.
  var base = ""
  weak var editor: EditorController?

  override var keyCommands: [UIKeyCommand]? { editor?.commands }

  override var inputAccessoryView: UIView? {
    get { editor?.accessory }
    set {}
  }

  override func insertText(_ text: String) {
    editor?.pressed()
    super.insertText(text)
  }

  override func deleteBackward() {
    editor?.pressed()
    if selectedRange == NSRange(location: 0, length: 0), markedTextRange == nil, editor?.backspace(self) == true {
      return
    }
    super.deleteBackward()
  }

  override func pressesBegan(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
    if let key = presses.first?.key, markedTextRange == nil, editor?.press(key, in: self) == true { return }
    super.pressesBegan(presses, with: event)
  }

  override func paste(_ sender: Any?) {
    if editor?.pasteBlocks(after: id) == true { return }
    super.paste(sender)
  }

  override func canPerformAction(_ action: Selector, withSender sender: Any?) -> Bool {
    if action == #selector(paste(_:)), UIPasteboard.general.contains(pasteboardTypes: [EditorController.blocksType]) {
      return true
    }
    return super.canPerformAction(action, withSender: sender)
  }

  /// Whether the caret sits on the input's first line, or its last when `last`.
  func edge(last: Bool) -> Bool {
    guard let position = selectedTextRange?.end else { return false }
    let caret = caretRect(for: position)
    let bound = caretRect(for: last ? endOfDocument : beginningOfDocument)
    return last ? caret.maxY >= bound.maxY - 1 : caret.minY <= bound.minY + 1
  }
}

/// A block of text: its marker (bullet, number, checkbox, toggle, quote bar, callout), indented by
/// its depth, beside its input.
/// A block's grip in the gutter left of the page column, shown on the block with the caret or
/// selected or lifted: a long press on it lifts the block, which the collection view's drag
/// interaction then moves.
final class Handle: UIImageView {
  static let size: CGFloat = 16

  private static let grip = UIGraphicsImageRenderer(size: CGSize(width: size, height: size)).image { context in
    let scale = size / 24
    for dot in Grip.dots {
      let radius = Grip.radius * scale
      context.cgContext.fillEllipse(
        in: CGRect(x: dot.x * scale - radius, y: dot.y * scale - radius, width: 2 * radius, height: 2 * radius))
    }
  }.withRenderingMode(.alwaysTemplate)

  init() {
    super.init(image: Self.grip)
    tintColor = Theme.UI.contentTertiary
    contentMode = .center
    translatesAutoresizingMaskIntoConstraints = false
    isAccessibilityElement = false
    isHidden = true
  }

  required init?(coder: NSCoder) { nil }

  /// Holds the handle in `cell`'s gutter, just before `leading`, centred `offset` below `line`.
  func place(in cell: UIView, beside leading: NSLayoutXAxisAnchor, on line: NSLayoutYAxisAnchor, offset: CGFloat = 0) {
    cell.addSubview(self)
    NSLayoutConstraint.activate([
      widthAnchor.constraint(equalToConstant: Self.size),
      trailingAnchor.constraint(equalTo: leading, constant: -1),
      centerYAnchor.constraint(equalTo: line, constant: offset),
    ])
  }

  /// Shown on a block with the caret, selected, or lifted.
  func show(_ state: UICellConfigurationState, caret: Bool = false) {
    isHidden = !(caret || state.isSelected || state.cellDragState != .none)
  }
}

final class TextCell: UICollectionViewCell {
  let input = BlockTextView(frame: .zero)
  let marker = UIButton(type: .custom)
  private let glyph = UILabel()
  private let bar = UIView()
  private let chrome = UIView()
  private let hint = UILabel()
  private let handle = Handle()
  private var lead: CGFloat = 16
  private var markerWidth: CGFloat = 0
  private var markerHeight: CGFloat = 22
  private var top: CGFloat = 3
  private var bottom: CGFloat = 3
  /// The input's height at a width, measured once per text: the cell states its height, unsolved.
  private var measured: (width: CGFloat, height: CGFloat)?
  private var tap: (() -> Void)?

  override init(frame: CGRect) {
    super.init(frame: frame)
    contentView.layer.cornerRadius = Theme.radiusSmall
    for view in [chrome, bar, marker, glyph, input, hint, handle] as [UIView] {
      view.translatesAutoresizingMaskIntoConstraints = true
      contentView.addSubview(view)
    }
    chrome.layer.cornerRadius = Theme.radiusSmall
    chrome.backgroundColor = Theme.UI.backgroundTertiary
    bar.backgroundColor = Theme.UI.contentSecondary
    bar.layer.cornerRadius = 1.5
    input.isScrollEnabled = false
    input.backgroundColor = .clear
    input.textContainer.lineFragmentPadding = 0
    input.textContainerInset = .zero
    input.allowsEditingTextAttributes = false
    input.adjustsFontForContentSizeCategory = true
    input.smartDashesType = .no
    input.keyboardDismissMode = .interactive
    marker.tintColor = Theme.UI.contentSecondary
    marker.contentHorizontalAlignment = .center
    marker.addAction(UIAction { [weak self] _ in self?.tap?() }, for: .touchUpInside)
    glyph.textAlignment = .center
    glyph.isUserInteractionEnabled = false
    hint.textColor = .placeholderText
    hint.isUserInteractionEnabled = false
  }

  required init?(coder: NSCoder) { nil }

  override var isSelected: Bool {
    didSet { contentView.backgroundColor = isSelected ? Theme.UI.backgroundSelected : .clear }
  }

  private func inputWidth(_ width: CGFloat) -> CGFloat {
    max(0, width - lead - markerWidth - 20)
  }

  private func height(_ width: CGFloat) -> CGFloat {
    let wide = inputWidth(width)
    if let measured, measured.width == wide { return top + measured.height + bottom }
    let tall = input.sizeThatFits(CGSize(width: wide, height: .greatestFiniteMagnitude)).height
    measured = (wide, tall)
    return top + tall + bottom
  }

  override func preferredLayoutAttributesFitting(_ attributes: UICollectionViewLayoutAttributes)
    -> UICollectionViewLayoutAttributes
  {
    let fitted = attributes.copy() as? UICollectionViewLayoutAttributes ?? attributes
    fitted.size.height = height(attributes.size.width)
    return fitted
  }

  override func layoutSubviews() {
    super.layoutSubviews()
    let width = contentView.bounds.width
    let wide = inputWidth(width)
    let tall = height(width) - top - bottom
    marker.frame = CGRect(x: lead, y: top, width: markerWidth, height: markerHeight)
    glyph.frame = marker.frame
    input.frame = CGRect(x: marker.frame.maxX, y: top, width: wide, height: tall)
    bar.frame = CGRect(x: lead + 4, y: top, width: 3, height: tall)
    chrome.frame = CGRect(x: lead - 10, y: top - 10, width: input.frame.maxX + 10 - (lead - 10), height: tall + 20)
    let inset = input.textContainerInset
    if !hint.isHidden {
      hint.sizeToFit()
      hint.frame.origin = CGPoint(x: input.frame.minX + inset.left, y: top + inset.top)
    }
    handle.frame = CGRect(
      x: lead - Handle.size - 1, y: marker.frame.midY - Handle.size / 2, width: Handle.size, height: Handle.size)
  }

  /// Shows `row` as `line` lays it out; an input being typed into keeps its text until its
  /// keystrokes land, and otherwise keeps its caret on the same character.
  func fill(_ row: BlockRow, _ line: Line, open: Bool, editor: EditorController) {
    input.id = row.id
    input.editor = editor
    input.delegate = editor
    input.isUserInteractionEnabled = !editor.selecting
    let type = row.type
    let font = Typeset.font(type, row.props)
    let code = type == "codeBlock"
    let inset = code ? UIEdgeInsets(top: 12, left: 12, bottom: 12, right: 12) : .zero
    if input.textContainerInset != inset { measured = nil }
    input.textContainerInset = inset
    input.backgroundColor = code ? .secondarySystemBackground : .clear
    input.layer.cornerRadius = code ? 10 : 0
    input.autocorrectionType = code ? .no : .default
    input.autocapitalizationType = code ? .none : .sentences
    input.spellCheckingType = code ? .no : .default
    let heading = type == "heading" ? Int(row.props["level"]?.number ?? 1) : 0
    top = [3, 18, 14, 10][min(heading, 3)] + (code || type == "callout" ? 10 : 0)
    bottom = 3 + (code || type == "callout" ? 10 : 0)
    lead = 16 + CGFloat(line.depth) * 26
    markerHeight = ceil(font.lineHeight)
    chrome.isHidden = type != "callout"
    bar.isHidden = type != "quote"
    tap = nil
    var config = UIButton.Configuration.plain()
    config.contentInsets = .zero
    config.baseForegroundColor = Theme.UI.contentPrimary
    var title: (String, UIFont)?
    var width: CGFloat = 26
    switch type {
    case "bulletListItem":
      title = (["•", "◦", "▪"][line.depth % 3], font)
    case "numberedListItem":
      title = ("\(line.number).", font.withSize(font.pointSize - 1))
      width = line.number >= 10 ? 34 : 26
    case "checkListItem":
      let checked = row.props["checked"] == .bool(true)
      config.image = UIImage(systemName: checked ? "checkmark.circle.fill" : "circle")
      config.preferredSymbolConfigurationForImage = .init(pointSize: font.pointSize - 1, weight: .regular)
      config.baseForegroundColor = checked ? Theme.UI.accentBase : Theme.UI.contentSecondary
      tap = { [weak editor] in editor?.check(row.id) }
    case "toggleListItem":
      config.image = UIImage(systemName: open ? "chevron.down" : "chevron.right")
      config.preferredSymbolConfigurationForImage = .init(pointSize: 13, weight: .semibold)
      config.baseForegroundColor = line.children > 0 ? Theme.UI.contentPrimary : Theme.UI.contentTertiary
      tap = { [weak editor] in editor?.fold(row.id) }
    case "callout":
      title = (row.props["emoji"]?.string ?? "💡", font)
      width = ceil(font.lineHeight) + 8
    case "quote":
      width = 18
    default:
      width = 0
    }
    marker.configuration = config
    glyph.text = title?.0
    glyph.font = title?.1
    marker.isUserInteractionEnabled = tap != nil
    markerWidth = width
    marker.accessibilityLabel =
      type == "checkListItem" ? (row.props["checked"] == .bool(true) ? "Checked" : "Unchecked")
      : type == "toggleListItem" ? (open ? "Collapse" : "Expand") : nil
    let typing = input.isFirstResponder && (editor.content.typing(row.id) || input.markedTextRange != nil)
    // While keys are still to land the input holds them, so its row's text is not set over them.
    if !typing {
      let rendered = Typeset.attributed(row.content, type, row.props)
      if Self.lay(rendered, into: input) {
        measured = nil
        input.base = EditorController.owned(rendered.string)
      }
    }
    input.typingAttributes = Typeset.attributes([:], type, row.props)
    hint.font = font
    hint.text = Self.hint(type, heading)
    refresh()
  }

  /// Shows the placeholder in an empty block being typed into, or in any empty block not of text.
  func refresh() {
    hint.isHidden = !(input.text ?? "").isEmpty || !(input.isFirstResponder || hint.text != Self.hint("paragraph", 0))
    setNeedsUpdateConfiguration()
    setNeedsLayout()
  }

  override func updateConfiguration(using state: UICellConfigurationState) {
    handle.show(state, caret: input.isFirstResponder)
  }

  func changed() {
    measured = nil
    refresh()
    fit()
  }

  /// Asks the list for the cell's height again when its text no longer fits the one it is shown at.
  func fit() {
    guard window != nil, bounds.width > 0, height(bounds.width) != bounds.height else { return }
    invalidateIntrinsicContentSize()
  }

  private static func hint(_ type: String, _ level: Int) -> String {
    switch type {
    case "heading": "Heading \(level)"
    case "bulletListItem", "numberedListItem", "toggleListItem": "List"
    case "checkListItem": "To-do"
    case "quote": "Quote"
    case "codeBlock": "Code"
    case "callout": "Callout"
    default: "Type ‘/’ for commands"
    }
  }

  /// Lays `rendered` into `input` in place, and says whether anything differed. Only the window of
  /// characters that differs is replaced, the selection moved through it, and where the characters
  /// already agree only the attributes that differ are set: a settled keystroke, whose row answers
  /// the text the input holds, leaves the characters under the caret, the selection, autocorrect
  /// and the undo stack as they were, whatever the attributes the row renders.
  @discardableResult
  static func lay(_ rendered: NSAttributedString, into input: UITextView) -> Bool {
    let storage = input.textStorage
    let was = storage.string
    let now = rendered.string
    var moved = false
    storage.beginEditing()
    if was != now {
      let old = was as NSString
      let new = now as NSString
      var prefix = 0
      while prefix < old.length, prefix < new.length, old.character(at: prefix) == new.character(at: prefix) {
        prefix += 1
      }
      var suffix = 0
      while suffix < old.length - prefix, suffix < new.length - prefix,
        old.character(at: old.length - 1 - suffix) == new.character(at: new.length - 1 - suffix)
      {
        suffix += 1
      }
      storage.replaceCharacters(
        in: NSRange(location: prefix, length: old.length - prefix - suffix),
        with: rendered.attributedSubstring(from: NSRange(location: prefix, length: new.length - prefix - suffix)))
      moved = true
    }
    rendered.enumerateAttributes(in: NSRange(location: 0, length: rendered.length)) { attributes, range, _ in
      var held = NSRange()
      let current = storage.attributes(at: range.location, longestEffectiveRange: &held, in: range)
      guard held != range || !(current as NSDictionary).isEqual(to: attributes) else { return }
      storage.setAttributes(attributes, range: range)
      moved = true
    }
    storage.endEditing()
    if was != now, input.isFirstResponder {
      input.selectedRange = mapped(input.selectedRange, from: was, to: now)
    }
    return moved
  }

  /// `range` in `old` moved through the change to `new`: before the change it stays, after it it
  /// shifts by the change's length, and inside it it lands at the change's end.
  static func mapped(_ range: NSRange, from old: String, to new: String) -> NSRange {
    let was = old as NSString
    let now = new as NSString
    var prefix = 0
    while prefix < was.length, prefix < now.length, was.character(at: prefix) == now.character(at: prefix) {
      prefix += 1
    }
    var suffix = 0
    while suffix < was.length - prefix, suffix < now.length - prefix,
      was.character(at: was.length - 1 - suffix) == now.character(at: now.length - 1 - suffix)
    {
      suffix += 1
    }
    let end = now.length - suffix
    func map(_ at: Int) -> Int {
      if at <= prefix { return at }
      if at >= was.length - suffix { return at + now.length - was.length }
      return end
    }
    let start = map(range.location)
    return NSRange(location: start, length: max(0, map(range.location + range.length) - start))
  }
}

/// A divider: a rule across the page.
final class RuleCell: UICollectionViewCell {
  private let rule = UIView()
  private let handle = Handle()
  private var lead: NSLayoutConstraint!

  override init(frame: CGRect) {
    super.init(frame: frame)
    contentView.layer.cornerRadius = Theme.radiusSmall
    rule.backgroundColor = Theme.UI.lineStandard
    rule.translatesAutoresizingMaskIntoConstraints = false
    contentView.addSubview(rule)
    lead = rule.leadingAnchor.constraint(equalTo: contentView.leadingAnchor, constant: 16)
    let height = contentView.heightAnchor.constraint(equalToConstant: 28)
    height.priority = .init(999)
    NSLayoutConstraint.activate([
      lead, height,
      rule.trailingAnchor.constraint(equalTo: contentView.trailingAnchor, constant: -20),
      rule.centerYAnchor.constraint(equalTo: contentView.centerYAnchor),
      rule.heightAnchor.constraint(equalToConstant: 1),
    ])
    handle.place(in: contentView, beside: rule.leadingAnchor, on: contentView.centerYAnchor)
    isAccessibilityElement = true
    accessibilityLabel = "Divider"
  }

  required init?(coder: NSCoder) { nil }

  override var isSelected: Bool {
    didSet { contentView.backgroundColor = isSelected ? Theme.UI.backgroundSelected : .clear }
  }

  override func updateConfiguration(using state: UICellConfigurationState) {
    handle.show(state)
  }

  func fill(_ line: Line) {
    lead.constant = 16 + CGFloat(line.depth) * 26
  }
}

/// An image, a file, a video, an audio clip or a table: shown as it is and moved as a block, its
/// content edited on the web.
final class MediaCell: UICollectionViewCell {
  private let stack = UIStackView()
  private let handle = Handle()
  private var lead: NSLayoutConstraint!
  private var shown = ""

  override init(frame: CGRect) {
    super.init(frame: frame)
    contentView.layer.cornerRadius = Theme.radiusSmall
    stack.axis = .vertical
    stack.alignment = .leading
    stack.spacing = 6
    stack.translatesAutoresizingMaskIntoConstraints = false
    contentView.addSubview(stack)
    lead = stack.leadingAnchor.constraint(equalTo: contentView.leadingAnchor, constant: 16)
    let bottom = contentView.bottomAnchor.constraint(equalTo: stack.bottomAnchor, constant: 8)
    bottom.priority = .init(999)
    NSLayoutConstraint.activate([
      lead, bottom,
      stack.trailingAnchor.constraint(equalTo: contentView.trailingAnchor, constant: -20),
      stack.topAnchor.constraint(equalTo: contentView.topAnchor, constant: 8),
    ])
    handle.place(in: contentView, beside: stack.leadingAnchor, on: stack.topAnchor, offset: 11)
  }

  required init?(coder: NSCoder) { nil }

  /// The path BlockNote's props hold for a file attached to the document, before its token.
  private static let attached = "/__convex_embedded/file/"

  /// The image's height as `ratio` of its width, given up for the 320-point cap.
  private static func aspect(_ image: UIView, _ ratio: CGFloat) -> NSLayoutConstraint {
    let fit = image.heightAnchor.constraint(equalTo: image.widthAnchor, multiplier: ratio)
    fit.priority = .defaultHigh
    return fit
  }

  override var isSelected: Bool {
    didSet { contentView.backgroundColor = isSelected ? Theme.UI.backgroundSelected : .clear }
  }

  override func updateConfiguration(using state: UICellConfigurationState) {
    handle.show(state)
  }

  func fill(
    _ row: BlockRow, _ line: Line, file: (String) -> URL?, edit: @escaping (String, Int, String) -> Void,
    loaded: @escaping () -> Void
  ) {
    lead.constant = 16 + CGFloat(line.depth) * 26
    let address = row.props["url"]?.string ?? ""
    let url = address.hasPrefix(Self.attached) ? file(String(address.dropFirst(Self.attached.count))) : URL(string: address)
    let key = "\(row.id)\(row.props)\(String(describing: row.table))\(url?.absoluteString ?? "")"
    guard key != shown else { return }
    shown = key
    for view in stack.arrangedSubviews { view.removeFromSuperview() }
    let name = row.props["name"]?.string.flatMap { $0.isEmpty ? nil : $0 } ?? url?.lastPathComponent ?? "Untitled"
    switch row.type {
    case "table":
      stack.addArrangedSubview(Self.table(Typeset.cells(row.table), edit: edit))
    case "image" where !address.isEmpty:
      let image = UIImageView()
      image.contentMode = .scaleAspectFit
      image.layer.cornerRadius = 10
      image.clipsToBounds = true
      image.backgroundColor = .secondarySystemFill
      image.translatesAutoresizingMaskIntoConstraints = false
      let pixels = (row.props["width"]?.number ?? 0, row.props["height"]?.number ?? 0)
      var fit = pixels.0 > 0 && pixels.1 > 0 ? Self.aspect(image, pixels.1 / pixels.0) : image.heightAnchor.constraint(equalToConstant: 180)
      stack.addArrangedSubview(image)
      NSLayoutConstraint.activate([
        image.widthAnchor.constraint(equalTo: stack.widthAnchor), fit,
        image.heightAnchor.constraint(lessThanOrEqualToConstant: 320),
      ])
      image.accessibilityLabel = name
      image.isAccessibilityElement = true
      if let url {
        Images.shared.load(url) { [weak self, weak image] picture in
          guard let self, let image, self.shown == key, let picture else { return }
          image.image = picture
          image.backgroundColor = .clear
          guard pixels.0 <= 0 || pixels.1 <= 0 else { return }
          fit.isActive = false
          fit = Self.aspect(image, picture.size.height / max(picture.size.width, 1))
          fit.isActive = true
          loaded()
        }
      }
      if let caption = row.props["caption"]?.string, !caption.isEmpty {
        let label = UILabel()
        label.text = caption
        label.font = .preferredFont(forTextStyle: .footnote)
        label.textColor = Theme.UI.contentSecondary
        stack.addArrangedSubview(label)
      }
    default:
      var config = UIButton.Configuration.gray()
      config.image = UIImage(
        systemName: row.type == "video" ? "play.rectangle" : row.type == "audio" ? "waveform" : "doc")
      config.imagePadding = 10
      config.title = name
      config.subtitle = url == nil ? "No file" : "Tap to open"
      config.titleLineBreakMode = .byTruncatingMiddle
      config.cornerStyle = .large
      config.contentInsets = .init(top: 12, leading: 14, bottom: 12, trailing: 14)
      let card = UIButton(configuration: config)
      card.contentHorizontalAlignment = .leading
      card.addAction(UIAction { _ in if let url { UIApplication.shared.open(url) } }, for: .touchUpInside)
      card.translatesAutoresizingMaskIntoConstraints = false
      stack.addArrangedSubview(card)
      card.widthAnchor.constraint(equalTo: stack.widthAnchor).isActive = true
    }
  }

  /// A table's grid that scrolls sideways, each cell of a keyed row a field whose text is written
  /// when its editing ends.
  private static func table(_ rows: [(key: String?, cells: [String])], edit: @escaping (String, Int, String) -> Void)
    -> UIView
  {
    let scroll = UIScrollView()
    scroll.showsHorizontalScrollIndicator = false
    let grid = UIStackView()
    grid.axis = .vertical
    grid.spacing = 1
    grid.backgroundColor = Theme.UI.lineStandard
    grid.layer.borderColor = Theme.UI.lineStandard.cgColor
    grid.layer.borderWidth = 1
    grid.layer.cornerRadius = Theme.radiusSmall
    grid.clipsToBounds = true
    for (index, row) in rows.enumerated() {
      let line = UIStackView()
      line.axis = .horizontal
      line.spacing = 1
      line.distribution = .fillEqually
      let font = UIFont.preferredFont(forTextStyle: index == 0 ? .headline : .body)
      let background: UIColor = index == 0 ? .tertiarySystemBackground : .secondarySystemBackground
      for (column, cell) in row.cells.enumerated() {
        let view: UIView
        if let key = row.key {
          let field = PaddedField()
          field.text = cell
          field.font = font
          field.adjustsFontForContentSizeCategory = true
          field.returnKeyType = .done
          field.accessibilityLabel = "Row \(index + 1), column \(column + 1)"
          field.addAction(UIAction { [weak field] _ in field?.resignFirstResponder() }, for: .editingDidEndOnExit)
          field.addAction(UIAction { [weak field] _ in edit(key, column, field?.text ?? "") }, for: .editingDidEnd)
          view = field
        } else {
          let label = PaddedLabel()
          label.text = cell
          label.numberOfLines = 0
          label.font = font
          view = label
        }
        view.backgroundColor = background
        view.widthAnchor.constraint(greaterThanOrEqualToConstant: 110).isActive = true
        line.addArrangedSubview(view)
      }
      grid.addArrangedSubview(line)
    }
    grid.translatesAutoresizingMaskIntoConstraints = false
    scroll.addSubview(grid)
    scroll.translatesAutoresizingMaskIntoConstraints = false
    NSLayoutConstraint.activate([
      grid.leadingAnchor.constraint(equalTo: scroll.contentLayoutGuide.leadingAnchor),
      grid.trailingAnchor.constraint(equalTo: scroll.contentLayoutGuide.trailingAnchor),
      grid.topAnchor.constraint(equalTo: scroll.contentLayoutGuide.topAnchor),
      grid.bottomAnchor.constraint(equalTo: scroll.contentLayoutGuide.bottomAnchor),
      scroll.frameLayoutGuide.heightAnchor.constraint(equalTo: grid.heightAnchor),
      grid.widthAnchor.constraint(greaterThanOrEqualTo: scroll.frameLayoutGuide.widthAnchor),
    ])
    let holder = UIView()
    holder.translatesAutoresizingMaskIntoConstraints = false
    holder.addSubview(scroll)
    NSLayoutConstraint.activate([
      scroll.leadingAnchor.constraint(equalTo: holder.leadingAnchor),
      scroll.trailingAnchor.constraint(equalTo: holder.trailingAnchor),
      scroll.topAnchor.constraint(equalTo: holder.topAnchor),
      scroll.bottomAnchor.constraint(equalTo: holder.bottomAnchor),
    ])
    holder.accessibilityLabel = "Table"
    return holder
  }
}

private final class PaddedField: UITextField {
  override func textRect(forBounds bounds: CGRect) -> CGRect { bounds.insetBy(dx: 10, dy: 8) }
  override func editingRect(forBounds bounds: CGRect) -> CGRect { bounds.insetBy(dx: 10, dy: 8) }
}

private final class PaddedLabel: UILabel {
  override func drawText(in rect: CGRect) {
    super.drawText(in: rect.insetBy(dx: 10, dy: 8))
  }

  override var intrinsicContentSize: CGSize {
    let size = super.intrinsicContentSize
    return CGSize(width: size.width + 20, height: size.height + 16)
  }
}

/// The images blocks show, each fetched once.
@MainActor
final class Images {
  static let shared = Images()
  private let cache = NSCache<NSURL, UIImage>()
  private var waiting: [URL: [(UIImage?) -> Void]] = [:]

  func load(_ url: URL, _ done: @escaping (UIImage?) -> Void) {
    if let held = cache.object(forKey: url as NSURL) { return done(held) }
    if waiting[url] != nil {
      waiting[url]?.append(done)
      return
    }
    waiting[url] = [done]
    Task {
      let picture = await Task.detached {
        let data = url.isFileURL ? try? Data(contentsOf: url) : try? await URLSession.shared.data(from: url).0
        return data.flatMap(UIImage.init(data:))?.preparingForDisplay()
      }.value
      if let picture { cache.setObject(picture, forKey: url as NSURL) }
      for waiter in waiting.removeValue(forKey: url) ?? [] { waiter(picture) }
    }
  }
}
