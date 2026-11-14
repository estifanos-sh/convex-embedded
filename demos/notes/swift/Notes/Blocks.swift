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

/// A block's rich text: its characters and the marks over them.
struct Rich: Decodable, Equatable {
  var text: String
  var marks: [Mark]

  var json: JSON {
    .object(["text": .string(text), "marks": .array(marks.map(\.json))])
  }
}

/// A block row as `documents:blocks` returns it: a class, so the page that read it, the pages'
/// results and the body's rows share one copy of it.
final class BlockRow: Decodable, Equatable, Identifiable {
  struct Children: Decodable, Equatable {
    let blocks: [String]?
  }

  let _id: String
  let type: String
  let props: [String: JSON]
  let content: Rich
  let table: JSON?
  let children: Children

  var id: String { _id }

  static func == (a: BlockRow, b: BlockRow) -> Bool {
    a === b
      || (a._id == b._id && a.type == b.type && a.props == b.props && a.content == b.content
        && a.table == b.table && a.children == b.children)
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

/// A document's body as its rows, read a page at a time and laid out by the document's and each
/// block's order, and the intents the editor sends about it: each a function of `blocks.ts`, sent
/// one at a time in the order the editor asked, so an intent always meets the text the one before
/// it left. Keystrokes into one block while a write runs are one write, the latest text with the
/// base the first of them saw, as `Title` writes the title.
@MainActor @Observable
final class Body {
  private(set) var loaded = false
  /// Whether every page of the blocks answered, so the lines are the whole body, not a prefix of it.
  private(set) var whole = false
  private(set) var saving = false
  private(set) var failure: String?
  @ObservationIgnored var committed: ((ContinuousClock.Instant) -> Void)?
  @ObservationIgnored var changed: (() -> Void)?
  /// Told each time the reads answer, with the blocks whose rows changed.
  @ObservationIgnored var answered: ((Set<String>) -> Void)?
  /// Told each intent's function and the bytes of its arguments.
  @ObservationIgnored var sent: ((String, Int) -> Void)?
  /// Told when a page of rows began to be read, once the editor has shown it.
  @ObservationIgnored var timed: ((ContinuousClock.Instant) -> Void)?
  /// Types text at the editor's caret through its text input, as a keyboard does.
  var keyboard: ((String) -> Void)?
  /// Puts the caret at the start of the first block.
  @ObservationIgnored var focusStart: (() -> Void)?
  /// Told that the block filed under the first id is now filed under the second, before the
  /// answer that shows it so: a block this device made is refiled under its hosted id once its
  /// insert settles.
  @ObservationIgnored var renamed: ((String, String) -> Void)?
  /// Puts the editor in a state a drill shows: `slash`, `format`, `select` or `type`.
  var tour: ((String) -> Void)?
  @ObservationIgnored var appeared: (() -> Void)?
  @ObservationIgnored private(set) var rows: [String: BlockRow] = [:]
  /// The pages' rows the last read met: a read looks up only those between the first and last that differ.
  @ObservationIgnored private var held: [BlockRow] = []
  @ObservationIgnored private(set) var lines: [Line] = []
  @ObservationIgnored private(set) var collapsed: Set<String> = []
  @ObservationIgnored private var queue: [Intent] = []
  @ObservationIgnored private var running: Intent?
  @ObservationIgnored private var drain: Task<Void, Never>?
  /// The content this device last wrote to a block, until the block's row is read again: the row
  /// can predate the write.
  @ObservationIgnored private var wrote: [String: Rich] = [:]
  @ObservationIgnored let documentId: String
  @ObservationIgnored private let client: ConvexClient
  @ObservationIgnored private let outline: Live<[String]>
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

  /// A write of a block's text computed when it is sent, on the content the device holds then: a
  /// keystroke from `base`, the text the input showed, or a mark over a UTF-16 range of it.
  private enum Change {
    case typing(text: String, base: String)
    case mark(from: Int, to: Int, key: String, value: JSON, base: String)

    func apply(_ held: Rich) -> Rich {
      switch self {
      case .typing(let text, let base): Edits.typed(held, base, text)
      case .mark(let from, let to, let key, let value, let base):
        Edits.marked(held, from: from, to: to, key: key, value: value, base: base)
      }
    }
  }

  private struct Intent {
    let name: String
    var args: [String: JSON]
    var change: Change?
    /// The block a keystroke wrote, which a later keystroke into it joins.
    var typed: String?
    let since: ContinuousClock.Instant
    let done: ((String?) -> Void)?
  }

  init(client: ConvexClient, documentId: String) {
    self.client = client
    self.documentId = documentId
    outline = Live(client, "documents:outline", ["id": documentId])
    blocks = Pages(client, "documents:blocks", ["id": documentId], numItems: 64)
    outline.changed = { [weak self] in self?.answer() }
    blocks.changed = { [weak self] in
      self?.paged = true
      self?.answer()
    }
  }

  var readFailure: String? { outline.failure ?? blocks.failure }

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
    running?.typed == id || queue.contains { $0.typed == id }
  }

  /// A keystroke: the block's input changed from `base` to `text`.
  func type(_ id: String, base: String, text: String) {
    if let last = queue.indices.last, queue[last].typed == id, case .typing(_, let first)? = queue[last].change {
      queue[last].change = .typing(text: text, base: first)
    } else {
      enqueue(
        Intent(
          name: "blocks:edit", args: ["id": .string(id)], change: .typing(text: text, base: base),
          typed: id, since: .now, done: nil))
    }
  }

  /// Sets `key` to `value` over the UTF-16 range `from` to `to` of `base`, the text the input
  /// showed, or clears it on `.null`.
  func mark(_ id: String, from: Int, to: Int, key: String, value: JSON, base: String) {
    enqueue(
      Intent(
        name: "blocks:edit", args: ["id": .string(id)],
        change: .mark(from: from, to: to, key: key, value: value, base: base),
        typed: nil, since: .now, done: nil))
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
      enqueue(Intent(name: name, args: args, change: nil, typed: nil, since: .now, done: { resume.resume(returning: $0) }))
    }
  }

  /// Sends `name` after the intents before it, without waiting for it.
  func post(_ name: String, _ args: [String: JSON]) {
    enqueue(Intent(name: name, args: args, change: nil, typed: nil, since: .now, done: nil))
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
    await drain?.value
  }

  func retry() {
    if failure != nil { failure = nil }
    reopen()
  }

  private func enqueue(_ intent: Intent) {
    queue.append(intent)
    guard drain == nil else { return }
    saving = true
    drain = Task { [weak self] in await self?.run() }
  }

  private func run() async {
    while !queue.isEmpty {
      let intent = queue.removeFirst()
      running = intent
      var send = intent.args
      var landed: (id: String, row: BlockRow, content: Rich)?
      if let change = intent.change {
        guard case .string(let id)? = send["id"], let row = rows[id] else {
          running = nil
          intent.done?(nil)
          continue
        }
        let content = change.apply(wrote[id] ?? row.content)
        send["content"] = content.json
        landed = (id, row, content)
      }
      let args = JSON.object(send)
      sent?(intent.name, (try? args.convexEncode().utf8.count) ?? 0)
      var made: String?
      do {
        if intent.name.hasPrefix("local/") {
          made = try await client.action(intent.name, with: send)
        } else if intent.name == "blocks:insert" || intent.name == "blocks:split" {
          made = try await client.mutation(intent.name, with: send)
        } else if intent.name == "blocks:indent" || intent.name == "blocks:outdent" {
          let _: Bool = try await client.mutation(intent.name, with: send)
        } else {
          try await client.mutation(intent.name, with: send)
        }
        if let landed, rows[landed.id] === landed.row { wrote[landed.id] = landed.content }
        if failure != nil { failure = nil }
        if intent.typed != nil { committed?(intent.since) }
      } catch {
        failure = describe(error)
      }
      running = nil
      if let made { follow(made) }
      intent.done?(made)
    }
    drain = nil
    saving = false
    drained = true
    answer()
  }

  /// Holds the id `id` answers until it answers another: a block made here is filed under its
  /// minted id until its insert settles, and is refiled under its hosted id then. A minted id is
  /// spelled with a `|`; a hosted one never changes.
  private func follow(_ id: String) {
    guard id.contains("|"), made[id] == nil else { return }
    let live = Live<String?>(client, "documents:block", ["id": id])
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
    if var current = running {
      moved(&current)
      running = current
    }
    if collapsed.remove(old) != nil { collapsed.insert(new) }
  }

  /// The rows as they now stand, once both reads and the first page of blocks answered, each later
  /// page growing them as it lands.
  private func read() {
    guard let order = outline.value, !blocks.broken, blocks.status != .loadingFirstPage else {
      changed?()
      return
    }
    if blocks.status == .canLoadMore { blocks.loadMore() }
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
    var relay = order != top
    var moved: Set<String> = []
    var arrived: Set<String> = []
    var added: [String] = []
    for row in results[start..<(results.count - end)] {
      arrived.insert(row.id)
      let was = rows.updateValue(row, forKey: row.id)
      if was != row {
        moved.insert(row.id)
        wrote[row.id] = nil
      }
      if let was {
        if seen.contains(row.id),
          was.type != row.type || was.children != row.children || was.props["start"] != row.props["start"]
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
    guard !moved.isEmpty || relay || grew || !loaded || drained else {
      changed?()
      return
    }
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
    changed?()
  }

  @ObservationIgnored private var top: [String] = []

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
      let ids = row.children.blocks ?? []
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
