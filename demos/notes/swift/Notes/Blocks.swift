import ConvexMobile
import Foundation
import Observation

/// A style over a run of a block's text as BlockNote writes it (`demos/notes/web/src/lib/blocks.ts`):
/// `from` and `to` count Unicode scalars.
struct Mark: Decodable, Equatable {
  var from: Int
  var to: Int
  var key: String
  var value: JSON

  private enum CodingKeys: String, CodingKey { case from, to, key, value }

  init(from: Int, to: Int, key: String, value: JSON) {
    self.from = from
    self.to = to
    self.key = key
    self.value = value
  }

  init(from decoder: Decoder) throws {
    let container = try decoder.container(keyedBy: CodingKeys.self)
    from = Int(try container.decode(Double.self, forKey: .from))
    to = Int(try container.decode(Double.self, forKey: .to))
    key = try container.decode(String.self, forKey: .key)
    value = try container.decodeIfPresent(JSON.self, forKey: .value) ?? .null
  }

  var json: JSON {
    .object(["from": .number(Double(from)), "to": .number(Double(to)), "key": .string(key), "value": value])
  }
}

/// A block's rich text: its characters and the marks over them. Its text math is
/// `demos/notes/lib/rich.ts`'s, which a private block's intents run here, over the plaintext only a
/// member's device opens (docs/spec/fields/sealed.yaml, Blind).
struct Rich: Decodable, Equatable {
  var text: String
  var marks: [Mark]

  var json: JSON {
    .object(["text": .string(text), "marks": .array(marks.map(\.json))])
  }

  private var scalars: Int { text.unicodeScalars.count }

  /// The scalar index of the UTF-16 offset `at` of `base`, the text an editor showed, in this text:
  /// past the change between them it moves with it, inside it it lands at the change's end; an
  /// offset inside a surrogate pair is taken as the scalar it splits.
  func scalar(_ at: Int, of base: String) -> Int {
    let current = Array(text.utf16)
    let shown = Array(base.utf16)
    var offset = at
    if shown != current {
      var prefix = 0
      while prefix < shown.count, prefix < current.count, shown[prefix] == current[prefix] { prefix += 1 }
      var suffix = 0
      while suffix + prefix < shown.count, suffix + prefix < current.count,
        shown[shown.count - suffix - 1] == current[current.count - suffix - 1]
      {
        suffix += 1
      }
      if at > prefix {
        offset = at >= shown.count - suffix ? at + current.count - shown.count : current.count - suffix
      }
    }
    var units = 0
    var index = 0
    for scalar in text.unicodeScalars {
      units += UTF16.width(scalar)
      if units > offset { return index }
      index += 1
    }
    return index
  }

  /// The text and marks over the scalars `from` to `to`, counted from `from`.
  func clipped(_ from: Int, _ to: Int) -> Rich {
    let all = Array(text.unicodeScalars)
    let start = max(0, min(from, all.count))
    let end = max(start, min(to, all.count))
    var view = String.UnicodeScalarView()
    view.append(contentsOf: all[start..<end])
    let marks = self.marks.compactMap { mark -> Mark? in
      let low = max(mark.from, start)
      let high = min(mark.to, end)
      return high > low ? Mark(from: low - start, to: high - start, key: mark.key, value: mark.value) : nil
    }
    return Rich(text: String(view), marks: marks)
  }

  /// This text with `key` set to `value` over the scalars `from` to `to`, or cleared there on `.null`.
  func marked(_ from: Int, _ to: Int, key: String, value: JSON) -> Rich {
    var kept: [Mark] = []
    for mark in marks {
      if mark.key != key || mark.to <= from || mark.from >= to {
        kept.append(mark)
        continue
      }
      if mark.from < from { kept.append(Mark(from: mark.from, to: from, key: key, value: mark.value)) }
      if mark.to > to { kept.append(Mark(from: to, to: mark.to, key: key, value: mark.value)) }
    }
    if value != .null, from < to { kept.append(Mark(from: from, to: to, key: key, value: value)) }
    return Rich(text: text, marks: kept)
  }

  /// Backspace at a block's start: `block`'s text and marks after this one's.
  func joined(_ block: Rich) -> Rich {
    let offset = scalars
    return Rich(
      text: text + block.text,
      marks: marks + block.marks.map { Mark(from: $0.from + offset, to: $0.to + offset, key: $0.key, value: $0.value) })
  }

  /// A markdown shortcut's text: `strip`, the prefix typed to ask for it, leaves its start.
  func stripped(_ strip: String) -> Rich {
    guard !strip.isEmpty, text.hasPrefix(strip) else { return self }
    return clipped(strip.unicodeScalars.count, scalars)
  }
}

/// One of a page's block orders as `pages:outline` returns it: the page's top level when it names
/// no `parent`, else the children of `parent`.
struct OrderRow: Decodable, Equatable {
  let parent: String?
  let blocks: [String]
}

/// A block row as `pages:blocks` returns it: a class, so the page that read it, the pages'
/// results and the body's rows share one copy of it. A private block's text and props are its
/// opened `sealed` value, its plain `content` and `props` left empty.
final class BlockRow: Decodable, Equatable, Identifiable {
  private struct Sealed: Decodable {
    let content: Rich
    let props: [String: JSON]
  }

  private enum CodingKeys: String, CodingKey { case _id, type, props, content, sealed, table }

  let _id: String
  let type: String
  let props: [String: JSON]
  let content: Rich
  let table: JSON?

  var id: String { _id }

  init(from decoder: Decoder) throws {
    let container = try decoder.container(keyedBy: CodingKeys.self)
    _id = try container.decode(String.self, forKey: ._id)
    type = try container.decode(String.self, forKey: .type)
    table = try container.decodeIfPresent(JSON.self, forKey: .table)
    if let sealed = try container.decodeIfPresent(Sealed.self, forKey: .sealed) {
      content = sealed.content
      props = sealed.props
    } else {
      content = try container.decode(Rich.self, forKey: .content)
      props = try container.decode([String: JSON].self, forKey: .props)
    }
  }

  static func == (a: BlockRow, b: BlockRow) -> Bool {
    a === b
      || (a._id == b._id && a.type == b.type && a.props == b.props && a.content == b.content
        && a.table == b.table)
  }
}

/// A block as the editor lays it out: its row, how deep it sits, and its place in a numbered list.
struct Line: Equatable {
  let id: String
  let parent: String?
  let depth: Int
  let number: Int
  let children: Int
}

/// A page's body as its rows, read a page at a time and laid out by the page's and each block's
/// order, and the intents the editor sends about it: each a function of `blocks.ts`, sent one at a
/// time in the order the editor asked, so an intent always meets the text the one before it left.
/// A keystroke is one `blocks:type` of the edit from the text the input showed (`base`) to what it
/// shows, which the handler lays onto the text as its run reads it; a mark is one `blocks:mark`
/// over a range of the text the input showed. The device holds no text of its own to lay an edit
/// on: a read can predate a write still landing. A keystroke into a shared block is handed to the
/// client as it is typed, never held behind a write still running: the client runs a device's
/// writes in the order they were made and keeps each from its call (docs/spec/principles.yaml,
/// NoLoss); one typed while another intent is still to be sent waits behind it, joined with the
/// keystrokes after it into one write, the latest text with the base the first of them saw.
///
/// A private space's text is sealed, and a handler sees only its envelope
/// (docs/spec/fields/sealed.yaml, Blind), so an intent that reads text computes the block's value
/// here, from what the block shows as the intent is made, and the `blocks:sealed*` mutation stores
/// it: the head run decides between two concurrent writes of one block. Its keystrokes are handed
/// to the client as shared ones are, each the block's whole value.
@MainActor @Observable
final class Body {
  private(set) var loaded = false
  /// Whether every page of the blocks answered, so the lines are the whole body, not a prefix of it.
  private(set) var whole = false
  /// Where the writes stand: none to resolve, keystrokes handed to the client (the task ending
  /// once every one handed so far resolved), or intents draining in order behind them.
  private enum Pipeline {
    case idle
    case keys(Task<Void, Never>)
    case drain(Task<Void, Never>)
  }

  private var pipeline: Pipeline = .idle
  /// The failure of each block's last write that failed, kept until that block writes again; `""`
  /// an intent of no one block.
  private var failures: [String: Failure] = [:]
  var saving: Bool {
    if case .idle = pipeline { false } else { true }
  }
  var failure: Failure? { failures.min { $0.key < $1.key }?.value }
  @ObservationIgnored var committed: ((ContinuousClock.Instant) -> Void)?
  /// Told when the head, or the head's row, changed: the lead field shows it, and no other block.
  @ObservationIgnored var headChanged: (() -> Void)?
  /// Told each time the reads answer, with the blocks whose rows changed.
  @ObservationIgnored var answered: ((Set<String>) -> Void)?
  /// Told each intent's function and the bytes of its arguments.
  @ObservationIgnored var sent: ((String, Int) -> Void)?
  /// Told when a page of rows began to be read, once the editor has shown it.
  @ObservationIgnored var timed: ((ContinuousClock.Instant) -> Void)?
  /// Types text at the editor's caret through its text input, as a keyboard does.
  var keyboard: ((String) -> Void)?
  /// Types text into the lead field (`Lead`), as a keyboard does, `⌫` a backspace: at the UTF-16
  /// offset given, else at its caret, else at the end of the title.
  var lead: ((String, Int?) -> Void)?
  /// Puts the caret in the lead field's second line, the head, at a UTF-16 offset, and types the
  /// text held while it moved there.
  @ObservationIgnored var leadCaret: ((Int, String) -> Void)?
  /// The rich text the lead field shows for a block, if it shows it.
  @ObservationIgnored var leadShown: ((String) -> Rich?)?
  /// Enter at a UTF-16 offset of the head as the lead field shows it: the editor splits it there.
  @ObservationIgnored var enterHead: ((Int, Rich) -> Void)?
  /// A slash command's kind chosen on the head as the lead field shows it: the head's id, where the
  /// command stood, the command if it is still in the text, and the text.
  @ObservationIgnored var slashHead: ((String, Kind, Int, String, String) -> Void)?
  /// Told that the block filed under the first id is now filed under the second, before the
  /// answer that shows it so: a block this device made is refiled under its hosted id once its
  /// insert settles.
  @ObservationIgnored var renamed: ((String, String) -> Void)?
  /// Told why the deployment refused a write; the device keeps it as a `rejected` revision.
  @ObservationIgnored var refused: ((String) -> Void)?
  @ObservationIgnored var appeared: (() -> Void)?
  @ObservationIgnored private(set) var rows: [String: BlockRow] = [:]
  /// The pages' rows the last read met: a read looks up only those between the first and last that differ.
  @ObservationIgnored private var held: [BlockRow] = []
  @ObservationIgnored private(set) var lines: [Line] = []
  @ObservationIgnored private(set) var collapsed: Set<String> = []
  @ObservationIgnored private var queue: [Intent] = []
  @ObservationIgnored private var running: Intent?
  /// Each keystroke handed to the client and still to resolve, by the order it was typed: held here,
  /// never captured by its task, so a refile moves it with every other intent and it returns under
  /// the id its block has when it does.
  @ObservationIgnored private var keyed: [Int: Intent] = [:]
  @ObservationIgnored private var strokes = 0
  @ObservationIgnored let space: String
  @ObservationIgnored let page: String
  /// Whether the page is in a private space, its blocks' text sealed.
  @ObservationIgnored let sealed: Bool
  /// The rich text the editor's input for a block shows, if it has one: a private block's intent
  /// reads it over the block's row, which can predate a write still landing.
  @ObservationIgnored var shown: ((String) -> Rich?)?
  @ObservationIgnored private let client: ConvexClient
  @ObservationIgnored private let outline: Live<[OrderRow]>
  @ObservationIgnored private let blocks: Pages<BlockRow>
  @ObservationIgnored private var files: [String: Live<String?>] = [:]
  /// The id each block this editor made answers now, held until it answers another (or none).
  @ObservationIgnored private var made: [String: Live<String?>] = [:]
  /// Whether a read is queued behind the answers the main queue is still handing out.
  @ObservationIgnored private var reading = false
  /// Whether the pages of blocks answered since the last read.
  @ObservationIgnored private var paged = false
  /// Whether every intent sent has landed since the last read: the editor shows the rows its
  /// inputs held back while typing, from that read's answer, not from `rows`, which can predate the
  /// last write (`docs/spec/mutations/settlement.yaml, Answered`).
  @ObservationIgnored private var drained = false

  /// A private block's value as this device wrote it, and whether its write is still to return.
  private struct Written {
    var type: String
    var content: Rich
    var props: [String: JSON]
    var running: Bool
  }

  /// Each private block's values as this device wrote them, oldest first: its writes still to
  /// return after the last that returned, held while one is still to return or its row is not yet
  /// read: once both, the row answers at or after every write
  /// (`docs/spec/mutations/settlement.yaml, Answered`). A refused write leaves the list, so the next
  /// write builds on the last value not refused (`demos/notes/lib/written.ts`).
  @ObservationIgnored private var written: [String: [Written]] = [:]

  private struct Intent {
    var name: String
    var args: [String: JSON]
    /// The block a keystroke wrote, which a later keystroke into it joins.
    var typed: String?
    let since: ContinuousClock.Instant
    let done: ((String?) -> Void)?
  }

  init(client: ConvexClient, space: String, page: String, sealed: Bool) {
    self.client = client
    self.space = space
    self.page = page
    self.sealed = sealed
    outline = Live(client, "pages:outline", ["id": page])
    blocks = Pages(client, "pages:blocks", ["id": page], numItems: 64)
    outline.changed = { [weak self] in self?.answer() }
    blocks.changed = { [weak self] in
      self?.paged = true
      self?.answer()
    }
  }

  var readFailed: Failure? { outline.failed ?? blocks.failed }

  func reopen() {
    outline.reopen()
    blocks.reopen()
  }

  func close() {
    outline.close()
    blocks.close()
    files.removeAll()
    made.removeAll()
  }

  /// Whether a keystroke into `id` is still to be written: its input is ahead of its row.
  func typing(_ id: String) -> Bool {
    keyed.values.contains { $0.typed == id } || running?.typed == id || queue.contains { $0.typed == id }
  }

  /// A keystroke: the block's input changed from `base` to `text`.
  func type(_ id: String, base: String, text: String) {
    let args: [String: JSON] = ["id": .string(id), "text": .string(text), "base": .string(base)]
    guard let call = routed("blocks:type", args) else { return }
    guard case .drain = pipeline else {
      key(id, call.0, call.1)
      return
    }
    if let last = queue.indices.last, queue[last].typed == id {
      if sealed {
        replace(id)
        queue[last].args = call.1
      } else {
        queue[last].args["text"] = .string(text)
      }
    } else {
      enqueue(Intent(name: call.0, args: call.1, typed: id, since: .now, done: nil))
    }
  }

  /// Sets `key` to `value` over the UTF-16 range `from` to `to` of `base`, the text the input
  /// showed, or clears it on `.null`.
  func mark(_ id: String, from: Int, to: Int, key: String, value: JSON, base: String) {
    post(
      "blocks:mark",
      [
        "id": .string(id), "base": .string(base), "from": .number(Double(from)), "to": .number(Double(to)),
        "key": .string(key), "value": value,
      ])
  }

  /// Where the file attached under `token` is read from, once `files:resolve` has answered: a
  /// `file://` URL while its bytes are only on this device.
  func file(_ token: String) -> URL? {
    if let held = files[token] { return held.value.flatMap { $0 }.flatMap(URL.init(string:)) }
    let live = Live<String?>(client, "files:resolve", ["token": token])
    live.changed = { [weak self] in
      guard let self else { return }
      let path = "/" + token
      answered?(Set(rows.values.filter { $0.props["url"]?.string?.hasSuffix(path) == true }.map(\.id)))
    }
    files[token] = live
    return nil
  }

  /// Sends `name` once every intent before it has landed; returns the id it made, if any.
  @discardableResult
  func send(_ name: String, _ args: [String: JSON]) async -> String? {
    await withCheckedContinuation { (resume: CheckedContinuation<String?, Never>) in
      guard let call = routed(name, args) else { return resume.resume(returning: nil) }
      enqueue(Intent(name: call.0, args: call.1, typed: nil, since: .now, done: { resume.resume(returning: $0) }))
    }
  }

  /// Sends `name` after the intents before it, without waiting for it.
  func post(_ name: String, _ args: [String: JSON]) {
    guard let call = routed(name, args) else { return }
    enqueue(Intent(name: call.0, args: call.1, typed: nil, since: .now, done: nil))
  }

  /// Shows or hides a toggle's children.
  func fold(_ id: String) {
    if collapsed.remove(id) == nil { collapsed.insert(id) }
    frames = nil
    lay()
    answered?([id])
  }

  /// Returns once every intent sent so far has landed or failed.
  func settle() async {
    switch pipeline {
    case .idle: return
    case .keys(let task), .drain(let task): await task.value
    }
  }

  /// Hands the keystroke `name` of `id` to the client now: its write's result is awaited after the
  /// ones handed over before it.
  private func key(_ id: String, _ name: String, _ args: [String: JSON]) {
    sent?(name, (try? JSON.object(args).convexEncode().utf8.count) ?? 0)
    strokes += 1
    let order = strokes
    keyed[order] = Intent(name: name, args: args, typed: id, since: .now, done: nil)
    let call = Task { [client] in try await client.mutation(name, with: args) }
    let before: Task<Void, Never>? = if case .keys(let task) = pipeline { task } else { nil }
    pipeline = .keys(Task { [weak self] in
      let outcome = await call.result
      await before?.value
      guard let self, let landed = keyed.removeValue(forKey: order) else { return }
      let block = landed.typed ?? ""
      switch outcome {
      case .success:
        release(landed.name, landed.args, applied: true)
        if failures[block] != nil { failures[block] = nil }
        committed?(landed.since)
      case .failure(let error):
        release(landed.name, landed.args, applied: false)
        let failed = Failure(error)
        if failed.code == .rejected { refused?(failed.message) } else { failures[block] = failed }
      }
      guard keyed.isEmpty, case .keys = pipeline else { return }
      pipeline = .idle
      drained = true
      answer()
    })
  }

  /// Shows a failure of an intent the editor could not send.
  func fail(_ message: String) {
    failures[""] = Failure(message: message)
  }

  func retry() {
    if !failures.isEmpty { failures = [:] }
    reopen()
  }

  private func enqueue(_ intent: Intent) {
    queue.append(intent)
    if case .drain = pipeline { return }
    let before: Task<Void, Never>? = if case .keys(let task) = pipeline { task } else { nil }
    pipeline = .drain(Task { [weak self] in
      await before?.value
      await self?.run()
    })
  }

  private func run() async {
    while !queue.isEmpty {
      let intent = queue.removeFirst()
      running = intent
      let send = intent.args
      let name = intent.name
      let args = JSON.object(send)
      sent?(name, (try? args.convexEncode().utf8.count) ?? 0)
      var made: String?
      var applied = false
      do {
        if name.hasPrefix("local/") {
          made = try await client.action(name, with: send)
        } else if name == "blocks:insert" || name == "blocks:split" || name == "blocks:sealedSplit" {
          made = try await client.mutation(name, with: send)
        } else if name == "blocks:indent" || name == "blocks:outdent" {
          let _: Bool = try await client.mutation(name, with: send)
        } else {
          try await client.mutation(name, with: send)
        }
        applied = true
      } catch {
        let failed = Failure(error)
        if failed.code == .rejected { refused?(failed.message) } else { failures[(running ?? intent).typed ?? ""] = failed }
      }
      // A refile while the call ran moved `running`, never `intent`: it returns under the new id.
      let landed = running ?? intent
      running = nil
      if applied {
        if failures[landed.typed ?? ""] != nil { failures[landed.typed ?? ""] = nil }
        if landed.typed != nil { committed?(landed.since) }
      }
      release(landed.name, landed.args, applied: applied)
      if let made {
        if sealed { adopt(made, landed.name, landed.args) }
        follow(made)
      }
      intent.done?(made)
    }
    pipeline = .idle
    drained = true
    answer()
  }

  /// The function and arguments an intent is sent as: a private block's as `seal` makes them.
  private func routed(_ name: String, _ args: [String: JSON]) -> (String, [String: JSON])? {
    sealed ? seal(name, args) : (name, args)
  }

  /// A shared block's intent as a private block's `blocks:sealed*` mutation, its value computed from
  /// what the block shows now (`shown`, else its row); nil when the block is not held. A new block's
  /// text, marks and props are sealed, its plain ones left empty: its whole value is the insert's,
  /// as a shared block's marks are a later `blocks:edit`.
  private func seal(_ name: String, _ args: [String: JSON]) -> (String, [String: JSON])? {
    func value(_ content: Rich, _ props: [String: JSON]) -> JSON {
      .object(["content": content.json, "props": .object(props)])
    }
    func number(_ key: String) -> Int { Int(args[key]?.number ?? 0) }
    var send = args
    send["space"] = .string(space)
    if name == "blocks:insert" {
      let text = args["text"] ?? .string("")
      let props = args["props"] ?? .object([:])
      let marks = args["marks"] ?? .array([])
      send["text"] = .string("")
      send["props"] = .object([:])
      send["marks"] = nil
      send["sealed"] = .object(["content": .object(["text": text, "marks": marks]), "props": props])
      return (name, send)
    }
    let reads = ["blocks:type", "blocks:mark", "blocks:set", "blocks:convert", "blocks:split", "blocks:merge"]
    guard reads.contains(name) else { return (name, args) }
    guard case .string(let id)? = args["id"], let row = held(id) else { return nil }
    let content = shown?(id) ?? leadShown?(id) ?? row.content
    let base = args["base"]?.string ?? content.text
    var next = row
    next.content = content
    switch name {
    case "blocks:mark":
      let from = content.scalar(number("from"), of: base)
      let to = content.scalar(number("to"), of: base)
      next.content = content.marked(from, to, key: args["key"]?.string ?? "", value: args["value"] ?? .null)
    case "blocks:set":
      next.type = args["type"]?.string ?? row.type
      next.props = args["props"].flatMap(Self.fields) ?? row.props
    case "blocks:convert":
      next.type = args["type"]?.string ?? row.type
      next.props = args["props"].flatMap(Self.fields) ?? row.props
      next.content = content.stripped(args["strip"]?.string ?? "")
    case "blocks:split":
      let at = content.scalar(number("at"), of: base)
      next.content = content.clipped(0, at)
      hold(id, next)
      return (
        "blocks:sealedSplit",
        [
          "space": .string(space), "id": .string(id), "type": args["next"]?["type"] ?? .string("paragraph"),
          "head": value(next.content, row.props),
          "tail": value(
            content.clipped(at, content.text.unicodeScalars.count),
            args["next"]?["props"].flatMap(Self.fields) ?? [:]),
        ]
      )
    case "blocks:merge":
      guard case .string(let into)? = args["into"], var target = held(into) else { return nil }
      target.content = (shown?(into) ?? leadShown?(into) ?? target.content).joined(content)
      hold(into, target)
      return (
        "blocks:sealedMerge",
        [
          "space": .string(space), "id": .string(id), "into": .string(into),
          "sealed": value(target.content, target.props),
        ]
      )
    default:
      break
    }
    hold(id, next)
    return (
      "blocks:sealedWrite",
      [
        "space": .string(space), "id": .string(id), "type": .string(next.type),
        "sealed": value(next.content, next.props),
      ]
    )
  }

  /// A private block's value: the latest this device wrote while it is held, else its row's.
  private func held(_ id: String) -> Written? {
    if let held = written[id]?.last { return held }
    guard let row = rows[id] else { return nil }
    return Written(type: row.type, content: row.content, props: row.props, running: false)
  }

  /// Holds `value` as `id`'s until its write, about to be made, returns.
  private func hold(_ id: String, _ value: Written) {
    var held = value
    held.running = true
    written[id, default: []].append(held)
  }

  /// Drops the write of `id` held before the last: its intent's arguments were replaced by the
  /// last's before it was sent, so it never returns.
  private func replace(_ id: String) {
    guard var values = written[id], values.count >= 2, values[values.count - 2].running else { return }
    values.remove(at: values.count - 2)
    written[id] = values
  }

  /// The block a private write `name` writes the value of.
  private static func target(_ name: String, _ args: [String: JSON]) -> String? {
    switch name {
    case "blocks:sealedWrite", "blocks:sealedSplit": args["id"]?.string
    case "blocks:sealedMerge": args["into"]?.string
    default: nil
    }
  }

  /// A private write `name` returned, `applied` or refused. The client returns a block's writes in
  /// the order they were made, so the first still running is this one: an applied write drops
  /// every value before it, a refused one only its own.
  private func release(_ name: String, _ args: [String: JSON], applied: Bool) {
    guard let id = Self.target(name, args), var values = written[id],
      let at = values.firstIndex(where: \.running)
    else { return }
    if applied {
      values[at].running = false
      values.removeFirst(at)
    } else {
      values.remove(at: at)
    }
    written[id] = values.isEmpty ? nil : values
    if name == "blocks:sealedMerge", let gone = args["id"]?.string { written[gone] = nil }
  }

  /// A private block this device made, `id`, held as its write named it until its row is read.
  private func adopt(_ id: String, _ name: String, _ args: [String: JSON]) {
    let sealed = name == "blocks:sealedSplit" ? args["tail"] : name == "blocks:insert" ? args["sealed"] : nil
    guard let sealed, let type = args["type"]?.string, let text = sealed["content"]?["text"]?.string,
      case .array(let marks)? = sealed["content"]?["marks"]
    else { return }
    let rich = Rich(
      text: text,
      marks: marks.compactMap { mark -> Mark? in
        guard let from = mark["from"]?.number, let to = mark["to"]?.number, let key = mark["key"]?.string else {
          return nil
        }
        return Mark(from: Int(from), to: Int(to), key: key, value: mark["value"] ?? .null)
      })
    written[id] = [Written(type: type, content: rich, props: sealed["props"].flatMap(Self.fields) ?? [:], running: false)]
  }

  private static func fields(_ json: JSON) -> [String: JSON]? {
    if case .object(let fields) = json { fields } else { nil }
  }

  /// Holds the id `id` answers until it answers another: a block made here is filed under its
  /// minted id until its insert settles, and is refiled under its hosted id then. A minted id is
  /// spelled with a `|`; a hosted one never changes.
  private func follow(_ id: String) {
    guard id.contains("|"), made[id] == nil else { return }
    let live = Live<String?>(client, "pages:block", ["id": id])
    live.changed = { [weak self] in self?.answer() }
    made[id] = live
  }

  /// Whether the block `id` is one this editor made whose new id is still to be shown.
  func follows(_ id: String) -> Bool {
    made[id] != nil
  }

  /// Reads the rows once the main queue has handed out every answer of the change that reached
  /// one: the client publishes a change's answers together, one subscription after another, so
  /// the read sees the outline, the pages and each followed id at the same change.
  private func answer() {
    guard !reading else { return }
    reading = true
    DispatchQueue.main.async { [weak self] in
      MainActor.assumeIsolated {
        guard let self else { return }
        self.reading = false
        self.read()
        if self.paged {
          self.paged = false
          self.timed?(self.blocks.began)
        }
      }
    }
  }

  /// Moves every intent still to be sent about `old` to `new`: a write naming `old` reaches the
  /// block too, but the editor matches the block's input to its keystrokes by the id it shows.
  private func rename(_ old: String, _ new: String) {
    func moved(_ intent: inout Intent) {
      if intent.typed == old { intent.typed = new }
      for (key, value) in intent.args where value == .string(old) { intent.args[key] = .string(new) }
    }
    for index in queue.indices { moved(&queue[index]) }
    keyed = keyed.mapValues { intent in
      var intent = intent
      moved(&intent)
      return intent
    }
    if var current = running {
      moved(&current)
      running = current
    }
    if collapsed.remove(old) != nil { collapsed.insert(new) }
    if let held = written.removeValue(forKey: old) { written[new] = held }
  }

  /// The rows as they now stand, once both reads and the first page of blocks answered, each later
  /// page growing them as it lands.
  private func read() {
    guard let orders = outline.value, !blocks.broken, blocks.status != .loadingFirstPage else { return }
    let was = head
    var order = top
    var reordered: Set<String> = []
    if outline.answers != outlined {
      outlined = outline.answers
      order = []
      var lists: [String: [String]] = [:]
      for row in orders {
        if let parent = row.parent { lists[parent] = row.blocks } else { order = row.blocks }
      }
      for (parent, ids) in lists where nested[parent] != ids { reordered.insert(parent) }
      for parent in nested.keys where lists[parent] == nil { reordered.insert(parent) }
      nested = lists
    }
    if blocks.status == .canLoadMore { blocks.loadMore() }
    written = written.filter { entry in entry.value.contains(where: \.running) || rows[entry.key] == nil }
    let grew = blocks.status == .exhausted && !whole
    let results = blocks.results
    var start = min(blocks.take(), held.count)
    while start < results.count, start < held.count, results[start] === held[start] { start += 1 }
    var end = 0
    while end < results.count - start, end < held.count - start,
      results[results.count - 1 - end] === held[held.count - 1 - end]
    {
      end += 1
    }
    var relay = order != top || !reordered.isDisjoint(with: seen)
    var moved: Set<String> = []
    var arrived: Set<String> = []
    var added: [String] = []
    for row in results[start..<(results.count - end)] {
      arrived.insert(row.id)
      let was = rows.updateValue(row, forKey: row.id)
      if was != row { moved.insert(row.id) }
      if let was {
        if seen.contains(row.id),
          was.type != row.type || was.props["start"] != row.props["start"]
        {
          relay = true
        }
      } else {
        added.append(row.id)
        if holes.contains(row.id) { relay = true }
      }
    }
    for row in held[start..<(held.count - end)] where !arrived.contains(row.id) {
      rows[row.id] = nil
      moved.insert(row.id)
      relay = true
    }
    held.replaceSubrange(start..<(held.count - end), with: results[start..<(results.count - end)])
    for (id, live) in made {
      guard let now = live.value, now != id else { continue }
      live.close()
      made[id] = nil
      relay = true
      if let now {
        rename(id, now)
        renamed?(id, now)
      }
    }
    guard !moved.isEmpty || relay || grew || !loaded || drained else { return }
    drained = false
    if grew { whole = true }
    top = order
    queue.removeAll { intent in
      guard case .string(let id)? = intent.args["id"], intent.name != "blocks:remove" else { return false }
      return rows[id] == nil && intent.name != "blocks:insert"
    }
    if relay || !loaded { frames = nil }
    if frames != nil {
      for id in added {
        guard let at = owed.removeValue(forKey: id), at < lines.count else { continue }
        let line = lines[at]
        lines[at] = Line(
          id: line.id, parent: line.parent, depth: line.depth, number: line.number, children: line.children + 1)
        moved.insert(line.id)
      }
    }
    if frames == nil || !added.isEmpty || grew { lay() }
    if !loaded { loaded = true }
    answered?(moved)
    if head != was || head.map(moved.contains) == true { headChanged?() }
  }

  @ObservationIgnored private var top: [String] = []

  /// The page's first top-level block when it is a paragraph: the second line of the lead field,
  /// which the editor's list leaves out.
  var head: String? {
    guard let first = top.first, rows[first]?.type == "paragraph" else { return nil }
    return first
  }
  /// Each block's children, by the outline's rows.
  @ObservationIgnored private(set) var nested: [String: [String]] = [:]
  /// The outline answer `nested` was read from.
  @ObservationIgnored private var outlined = -1

  private struct Frame {
    let ids: [String]
    let parent: String?
    let depth: Int
    var at = 0
    var number = 0
  }

  /// Where the last walk stopped, at the first block no page held; nil when the next walk starts over.
  @ObservationIgnored private var frames: [Frame]?
  @ObservationIgnored private var seen: Set<String> = []
  @ObservationIgnored private var holes: Set<String> = []
  /// The line of each laid block counting a child that no page held yet.
  @ObservationIgnored private var owed: [String: Int] = [:]
  /// How many walks started over: lines another walk has not restarted only grow at their end.
  @ObservationIgnored private(set) var walks = 0

  /// The lines the rows spell: each block once, in its parent's order, beneath a toggle only when
  /// the toggle is open; until every page answered, the order's prefix up to the first block no page
  /// held (`docs/spec/principles.yaml, Deterministic`), skipping one missing inside the lines shown.
  private func lay() {
    let resumed = frames
    var walk = resumed ?? [Frame(ids: top, parent: nil, depth: 0)]
    var laid: [Line] = []
    var last: String?
    var shown: Set<String> = []
    if resumed == nil {
      last = lines.last { rows[$0.id] != nil }?.id
      if !whole { shown = Set(lines.map(\.id)) }
      laid.reserveCapacity(rows.count)
      seen.removeAll(keepingCapacity: true)
      holes.removeAll()
      owed.removeAll()
      walks += 1
    } else {
      swap(&laid, &lines)
    }
    var passed = last == nil
    var missing: Int?
    while let inner = walk.indices.last {
      guard walk[inner].at < walk[inner].ids.count else {
        walk.removeLast()
        continue
      }
      let id = walk[inner].ids[walk[inner].at]
      guard let row = rows[id] else {
        if !whole, !shown.contains(id) {
          missing = missing ?? laid.count
          if passed { break }
        }
        holes.insert(id)
        walk[inner].at += 1
        continue
      }
      walk[inner].at += 1
      guard seen.insert(id).inserted else { continue }
      if id == last { passed = true }
      if row.type == "numberedListItem" {
        walk[inner].number = walk[inner].number == 0 ? Int(row.props["start"]?.number ?? 1) : walk[inner].number + 1
      } else {
        walk[inner].number = 0
      }
      let ids = nested[id] ?? []
      var children = 0
      for child in ids {
        if rows[child] != nil { children += 1 } else { owed[child] = laid.count }
      }
      let frame = walk[inner]
      laid.append(Line(id: id, parent: frame.parent, depth: frame.depth, number: frame.number, children: children))
      if !collapsed.contains(id) || row.type != "toggleListItem" {
        walk.append(Frame(ids: ids, parent: id, depth: frame.depth + 1))
      }
    }
    frames = walk
    if !passed, let missing {
      laid.removeSubrange(missing...)
      frames = nil
    }
    lines = laid
  }
}
