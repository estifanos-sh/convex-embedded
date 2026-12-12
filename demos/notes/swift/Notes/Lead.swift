import SwiftUI
import UIKit

/// The page's title and its first paragraph as one text input, as Apple Notes shows a note's title
/// and the body under it: Enter in the title opens a line under it in the same input, so the
/// keyboard keeps the caret and every key typed after it.
struct LeadField: UIViewRepresentable {
  let page: PageModel

  func makeCoordinator() -> Lead { Lead(title: page.title, body: page.body) }

  func makeUIView(context: Context) -> LeadTextView { context.coordinator.input }

  func updateUIView(_ view: LeadTextView, context: Context) {
    view.isEditable = page.editable
    context.coordinator.render()
  }

  func sizeThatFits(_ proposal: ProposedViewSize, uiView: LeadTextView, context: Context) -> CGSize? {
    guard let width = proposal.width else { return nil }
    return CGSize(width: width, height: uiView.sizeThatFits(CGSize(width: width, height: .greatestFiniteMagnitude)).height)
  }
}

final class LeadTextView: UITextView {
  let hint = UILabel()
  weak var lead: Lead?

  override var inputAccessoryView: UIView? {
    get { lead?.accessory }
    set {}
  }

  override func pressesBegan(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
    if let key = presses.first?.key, markedTextRange == nil, lead?.press(key) == true { return }
    super.pressesBegan(presses, with: event)
  }

  override func layoutSubviews() {
    super.layoutSubviews()
    hint.sizeToFit()
    hint.frame.origin = .zero
  }
}

/// The lead field's text as the page holds it. Its first line is the title, written as
/// `pages:editTitle` (or `pages:sealTitle`) with the title the field showed as its base; its second,
/// when the page's first top-level block is a paragraph (`Body.head`), is that block, each
/// keystroke a `blocks:type` of it. A newline typed in the title makes each new line a paragraph
/// at the top of the body, the first of them the second line; Enter in the second line splits that
/// block and the caret moves to the new one, as in any block; removing the newline between the two
/// lines joins the block's text onto the title, its children moving up to the top level. Every
/// keystroke is handed to the client as it is typed; one typed in a line whose insert has not
/// returned its id yet is written, in order, as soon as it has.
@MainActor
final class Lead: NSObject, UITextViewDelegate {
  let input = LeadTextView()
  private let title: Title
  private let body: Body
  /// The text the input showed before its latest change.
  private var shown = ""
  private var keystroke = Keystroke.rest
  /// A paragraph this field inserted as its second line, shown from its keys until it is the head.
  private var made: Made?
  /// Heads this field joined onto the title, each left out until its removal lands.
  private var joined: Set<String> = []
  /// The slash command's kinds above the keyboard while one is typed on the second line, as a
  /// block's (`EditorController`): where its `/` stands in that line, and one Escape dismissed.
  private let slash = Toolbar()
  private var slashAt: Int?
  private var dismissedSlash: Int?

  /// The keystroke the input is taking: `changed` carries the range of the shown text the input is
  /// replacing, and with what, from `shouldChangeTextIn` to `textViewDidChange`; `split` holds while
  /// Enter in the second line moves the caret to the block it split off, until `caret` or the end
  /// of editing.
  private enum Keystroke {
    case rest
    case changed(range: NSRange, text: String)
    case split
  }

  /// `asked` ends on the insert's id, `minted` once the body's head is that id.
  private enum Made {
    case asked(text: String, keys: [(base: String, text: String)], join: Bool)
    case minted(id: String, text: String)

    var id: String? {
      if case .minted(let id, _) = self { id } else { nil }
    }

    var text: String {
      switch self {
      case .asked(let text, _, _), .minted(_, let text): text
      }
    }

    /// Joined onto the title before its id came: it leaves once minted.
    var leaves: Bool {
      if case .asked(_, _, true) = self { true } else { false }
    }
  }

  init(title: Title, body: Body) {
    self.title = title
    self.body = body
    super.init()
    input.delegate = self
    input.lead = self
    slash.choose = { [weak self] kind in self?.choose(kind) }
    input.isScrollEnabled = false
    input.backgroundColor = .clear
    input.textContainer.lineFragmentPadding = 0
    input.textContainerInset = .zero
    input.adjustsFontForContentSizeCategory = true
    input.smartDashesType = .no
    input.autocapitalizationType = .sentences
    input.accessibilityLabel = "Page title"
    input.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
    input.hint.text = "Untitled"
    input.hint.font = Self.titleFont
    input.hint.textColor = .placeholderText
    input.hint.isUserInteractionEnabled = false
    input.hint.adjustsFontForContentSizeCategory = true
    input.registerForTraitChanges([UITraitPreferredContentSizeCategory.self]) { (input: LeadTextView, _) in
      input.lead?.render()
    }
    input.addSubview(input.hint)
    input.typingAttributes = Self.titled
    title.changed = { [weak self] in self?.render() }
    body.headChanged = { [weak self] in self?.render() }
    body.leadCaret = { [weak self] at, typing in self?.caret(at, typing) }
    body.leadShown = { [weak self] id in self?.rich(id) }
    body.lead = { [weak self] text, at in self?.type(text, at: at) }
    render()
  }

  private static var titleFont: UIFont { Typeset.face(Theme.scalePageTitleSize, .bold, .title1) }

  private static var titled: [NSAttributedString.Key: Any] {
    let paragraph = NSMutableParagraphStyle()
    paragraph.paragraphSpacing = Theme.spaceSm
    return [
      .font: titleFont, .foregroundColor: Theme.UI.contentPrimary, .kern: Theme.scalePageTitleTracking,
      .paragraphStyle: paragraph,
    ]
  }

  /// The head the field shows: the body's, unless this field joined it onto the title.
  private var head: String? {
    guard let head = body.head, !joined.contains(head) else { return nil }
    return head
  }

  /// The text before the first newline and the text after it, if any.
  private static func lines(_ text: String) -> (title: String, line: String?) {
    guard let at = text.firstIndex(of: "\n") else { return (text, nil) }
    return (String(text[..<at]), String(text[text.index(after: at)...]))
  }

  // MARK: Showing

  /// Shows the title and the head as the page holds them, except a part with a keystroke still to
  /// land, which shows its keys.
  func render() {
    if let id = made?.id, body.head == id { made = nil }
    joined = joined.filter { body.rows[$0] != nil }
    guard input.markedTextRange == nil else { return }
    let editing = input.isFirstResponder
    let now = input.attributedText ?? NSAttributedString()
    let parts = Self.lines(now.string)
    let titleLength = (parts.title as NSString).length
    let rendered = NSMutableAttributedString(string: title.draft, attributes: Self.titled)
    // The newline ends the title's paragraph, so the text storage gives it the title's style; built
    // any other way, `rendered` never equals what the input holds, and every keystroke would replace
    // the text under the keyboard, which then puts the caret back where it was a write ago.
    if let made, !made.leaves {
      rendered.append(NSAttributedString(string: "\n", attributes: Self.titled))
      rendered.append(NSAttributedString(string: made.text, attributes: Typeset.attributes([:], "paragraph", Typeset.base)))
    } else if let head, let row = body.rows[head] {
      rendered.append(NSAttributedString(string: "\n", attributes: Self.titled))
      if editing, body.typing(head), let line = parts.line {
        let length = (Self.lines(line).title as NSString).length
        rendered.append(now.attributedSubstring(from: NSRange(location: titleLength + 1, length: length)))
      } else {
        rendered.append(Typeset.attributed(row.content, "paragraph", row.props))
      }
    }
    input.hint.isHidden = !title.draft.isEmpty
    guard !now.isEqual(to: rendered) else { return }
    if editing {
      let selection = TextCell.mapped(input.selectedRange, from: now.string, to: rendered.string)
      input.attributedText = rendered
      input.selectedRange = selection
    } else {
      input.attributedText = rendered
    }
    shown = EditorController.owned(rendered.string)
    typing()
    input.invalidateIntrinsicContentSize()
  }

  /// The head's rich text as the field shows it, for a private block's write.
  private func rich(_ id: String) -> Rich? {
    guard id == made?.id || (made == nil && id == head) else { return nil }
    let storage = input.textStorage
    let parts = Self.lines(storage.string)
    guard parts.line != nil else { return nil }
    let start = (parts.title as NSString).length + 1
    let text = EditorController.owned(parts.line ?? "")
    var marks: [Mark] = []
    var scalar = 0
    storage.enumerateAttribute(.marks, in: NSRange(location: start, length: storage.length - start)) { value, range, _ in
      let run = (storage.string as NSString).substring(with: range).unicodeScalars.count
      for (key, value) in (value as? Marks)?.values ?? [:] {
        marks.append(Mark(from: scalar, to: scalar + run, key: key, value: value))
      }
      scalar += run
    }
    return Rich(text: text, marks: marks)
  }

  /// Puts the caret at `at` in the second line and types `typed` there.
  private func caret(_ at: Int, _ typed: String) {
    keystroke = .rest
    render()
    if !input.isFirstResponder { input.becomeFirstResponder() }
    let parts = Self.lines(shown)
    let start = (parts.title as NSString).length + 1
    let length = (shown as NSString).length
    input.selectedRange = NSRange(location: min(length, start + at), length: 0)
    if !typed.isEmpty { input.insertText(typed) }
  }

  /// Types `text` at `at`, else at the caret, which starts at the title's end.
  private func type(_ text: String, at: Int?) {
    if !input.isFirstResponder {
      input.becomeFirstResponder()
      input.selectedRange = NSRange(location: (Self.lines(shown).title as NSString).length, length: 0)
    }
    if let at { input.selectedRange = NSRange(location: min(at, (shown as NSString).length), length: 0) }
    for character in text {
      if character == "⌫" { input.deleteBackward() } else { input.insertText(String(character)) }
    }
  }

  /// The title's look on the first line, the body's on the second.
  private func typing() {
    let titleLength = (Self.lines(shown).title as NSString).length
    if input.selectedRange.location <= titleLength {
      input.typingAttributes = Self.titled
    } else if input.selectedRange.location == titleLength + 1 {
      input.typingAttributes = Typeset.attributes([:], "paragraph", head.flatMap { body.rows[$0]?.props } ?? Typeset.base)
    }
  }

  // MARK: Slash

  var accessory: UIView? { slash.matches.isEmpty ? nil : slash.bar }

  /// The slash command the caret ends on the second line, while that line is a block's.
  private func updateSlash() {
    let parts = Self.lines(input.text ?? "")
    let start = (parts.title as NSString).length + 1
    let caret = input.selectedRange
    var found: Int?
    if let line = parts.line, made?.id ?? head != nil, caret.location >= start {
      found = EditorController.slashCommand(line as NSString, caret: NSRange(location: caret.location - start, length: caret.length))
    }
    guard let found, found != dismissedSlash, let line = parts.line as NSString? else {
      if found == nil { dismissedSlash = nil }
      return hideSlash()
    }
    let matches = Kind.matching(line.substring(with: NSRange(location: found + 1, length: caret.location - start - found - 1)))
    guard !matches.isEmpty else { return hideSlash() }
    slashAt = found
    offer(matches)
  }

  private func hideSlash() {
    slashAt = nil
    offer([])
  }

  /// Shows `matches` in the bar, which stands above the keyboard only while there are any.
  private func offer(_ matches: [Kind]) {
    guard slash.matches != matches else { return }
    let opened = slash.matches.isEmpty != matches.isEmpty
    slash.matches = matches
    slash.highlighted = 0
    if opened { input.reloadInputViews() }
  }

  /// A hardware key the slash bar takes: the arrows move its highlight, Escape dismisses it.
  func press(_ key: UIKey) -> Bool {
    guard slashAt != nil, !slash.matches.isEmpty else { return false }
    let count = slash.matches.count
    switch key.keyCode {
    case .keyboardUpArrow: slash.highlighted = (slash.highlighted + count - 1) % count
    case .keyboardDownArrow: slash.highlighted = (slash.highlighted + 1) % count
    case .keyboardEscape:
      dismissedSlash = slashAt
      hideSlash()
    default: return false
    }
    return true
  }

  /// A kind chosen for the head: the command leaves its text, as in a block, and the editor does
  /// the rest (`Body.slashHead`).
  private func choose(_ kind: Kind) {
    guard let at = slashAt, let id = made?.id ?? head else { return }
    let parts = Self.lines(input.text ?? "")
    let start = (parts.title as NSString).length + 1
    let command = NSRange(location: start + at, length: input.selectedRange.location - start - at)
    let typed = ((input.text ?? "") as NSString).substring(with: command)
    hideSlash()
    let converts = at == 0 && kind.text && kind != .image
    // A command typed mid-line takes the space that set it off with it.
    let spaced = at > 0 && ((input.text ?? "") as NSString).character(at: command.location - 1) == 0x20
    let removed = spaced ? NSRange(location: command.location - 1, length: command.length + 1) : command
    if !converts {
      input.textStorage.replaceCharacters(in: removed, with: "")
      input.selectedRange = NSRange(location: removed.location, length: 0)
      keystroke = .changed(range: removed, text: "")
      textViewDidChange(input)
    }
    if kind.type != "paragraph" { input.resignFirstResponder() }
    body.slashHead?(id, kind, converts ? at : removed.location - start, converts ? typed : "", Self.lines(input.text ?? "").line ?? "")
  }

  // MARK: Typing

  func textViewDidChangeSelection(_ textView: UITextView) {
    typing()
    updateSlash()
  }

  func textViewDidEndEditing(_ textView: UITextView) {
    keystroke = .rest
    hideSlash()
    render()
  }

  func textView(_ textView: UITextView, shouldChangeTextIn range: NSRange, replacementText text: String) -> Bool {
    if case .split = keystroke {
      body.keyboard?(text)
      return false
    }
    if text == "\n", slashAt != nil, slash.matches.indices.contains(slash.highlighted) {
      choose(slash.matches[slash.highlighted])
      return false
    }
    let parts = Self.lines(shown)
    let titleLength = (parts.title as NSString).length
    if text == "\n", parts.line != nil, made == nil, range.location > titleLength {
      if range.length > 0 {
        input.textStorage.replaceCharacters(in: range, with: "")
        keystroke = .changed(range: range, text: "")
        textViewDidChange(input)
      }
      guard let rich = rich(head ?? "") else { return false }
      keystroke = .split
      body.enterHead?(range.location - titleLength - 1, rich)
      return false
    }
    keystroke = .changed(range: range, text: text)
    return true
  }

  func textViewDidChange(_ textView: UITextView) {
    let text = EditorController.owned(input.text ?? "")
    let before = shown
    shown = text
    let edit: (range: NSRange, text: String)
    if case .changed(let range, let typed) = keystroke {
      edit = (range, typed)
      keystroke = .rest
    } else {
      edit = Self.edit(before, text)
    }
    guard input.markedTextRange == nil || before != text else { return }
    let was = Self.lines(before)
    let parts = text.components(separatedBy: "\n")
    let separator = was.line == nil ? nil : (was.title as NSString).length
    let caret = edit.range.location + (edit.text as NSString).length
    if let separator, edit.range.location <= separator, edit.range.location + edit.range.length > separator {
      join()
      top(parts, keeping: false)
      render()
      input.selectedRange = NSRange(location: min(caret, (shown as NSString).length), length: 0)
    } else if let separator, let line = was.line, edit.range.location > separator {
      second(base: line, text: parts.count > 1 ? parts[1] : "")
      if parts.count > 2 { below(Array(parts.dropFirst(2))) }
    } else {
      top(parts, keeping: separator != nil)
    }
    render()
    typing()
    updateSlash()
  }

  /// The range of `before` that `after` replaced, and its replacement, when the input did not say.
  private static func edit(_ before: String, _ after: String) -> (range: NSRange, text: String) {
    let was = before as NSString
    let now = after as NSString
    var prefix = 0
    while prefix < was.length, prefix < now.length, was.character(at: prefix) == now.character(at: prefix) { prefix += 1 }
    var suffix = 0
    while suffix < was.length - prefix, suffix < now.length - prefix,
      was.character(at: was.length - 1 - suffix) == now.character(at: now.length - 1 - suffix)
    {
      suffix += 1
    }
    return (
      NSRange(location: prefix, length: was.length - prefix - suffix),
      now.substring(with: NSRange(location: prefix, length: now.length - prefix - suffix))
    )
  }

  /// The lines of the text up to the head's: the first is the title, each other a new paragraph at
  /// the top of the body.
  private func top(_ parts: [String], keeping head: Bool) {
    let lines = head ? Array(parts.dropLast()) : parts
    title.type(lines.first ?? "")
    let fresh = Array(lines.dropFirst())
    guard let first = fresh.first else { return }
    made = .asked(text: first, keys: [], join: false)
    Task {
      var after: String?
      for (index, text) in fresh.enumerated() {
        guard
          let id = await body.send("blocks:insert", [
            "space": .string(body.space), "page": .string(body.page), "parent": .null,
            "after": after.map(JSON.string) ?? .null, "type": .string("paragraph"), "props": .object(Typeset.base),
            "text": .string(text),
          ])
        else {
          if index == 0 { made = nil }
          render()
          return
        }
        if index == 0 { landed(id) }
        after = id
      }
    }
  }

  /// The paragraph made as the second line has its id: the keys typed into it are written now.
  private func landed(_ id: String) {
    guard case .asked(let text, let keys, let join) = made else { return }
    for key in keys { body.type(id, base: key.base, text: key.text) }
    if join {
      made = nil
      retire(id)
    } else {
      made = .minted(id: id, text: text)
    }
    render()
  }

  /// A keystroke in the second line.
  private func second(base: String, text: String) {
    switch made {
    case .asked(_, let keys, let join):
      made = .asked(text: text, keys: keys + [(base, text)], join: join)
    case .minted(let id, _):
      body.type(id, base: base, text: text)
      made = .minted(id: id, text: text)
    case nil:
      if let head { body.type(head, base: base, text: text) }
    }
  }

  /// Lines typed or pasted after the second: new paragraphs after the head, in order.
  private func below(_ lines: [String]) {
    guard let start = made?.id ?? head else { return }
    Task {
      var after = start
      for text in lines {
        guard
          let id = await body.send("blocks:insert", [
            "space": .string(body.space), "page": .string(body.page), "parent": .null,
            "after": .string(after), "type": .string("paragraph"), "props": .object(Typeset.base),
            "text": .string(text),
          ])
        else { return }
        after = id
      }
    }
  }

  /// The newline under the title went: the head's text joined the title, and the head leaves.
  private func join() {
    switch made {
    case .minted(let id, _):
      made = nil
      retire(id)
    case .asked(let text, let keys, _):
      made = .asked(text: text, keys: keys, join: true)
    case nil:
      if let head { retire(head) }
    }
  }

  /// Moves `id`'s children up to the top level after it, keeping their order, and removes it.
  private func retire(_ id: String) {
    joined.insert(id)
    for child in (body.nested[id] ?? []).reversed() { body.post("blocks:outdent", ["id": .string(child)]) }
    body.post("blocks:remove", ["ids": .array([.string(id)])])
  }
}
