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

  private struct Intent {
    let name: String
    var args: [String: JSON]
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
    if let last = queue.indices.last, queue[last].typed == id {
      queue[last].args["text"] = .string(text)
    } else {
      enqueue(
        Intent(
          name: "blocks:type", args: ["id": .string(id), "text": .string(text), "base": .string(base)],
          typed: id, since: .now, done: nil))
    }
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
      enqueue(Intent(name: name, args: args, typed: nil, since: .now, done: { resume.resume(returning: $0) }))
    }
  }

  /// Sends `name` after the intents before it, without waiting for it.
  func post(_ name: String, _ args: [String: JSON]) {
    enqueue(Intent(name: name, args: args, typed: nil, since: .now, done: nil))
  }

  /// Shows or hides a toggle's children.
  func fold(_ id: String) {
    if collapsed.remove(id) == nil { collapsed.insert(id) }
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
      let args = JSON.object(intent.args)
      sent?(intent.name, (try? args.convexEncode().utf8.count) ?? 0)
      var made: String?
      do {
        if intent.name.hasPrefix("local/") {
          made = try await client.action(intent.name, with: intent.args)
        } else if intent.name == "blocks:insert" || intent.name == "blocks:split" {
          made = try await client.mutation(intent.name, with: intent.args)
        } else if intent.name == "blocks:indent" || intent.name == "blocks:outdent" {
          let _: Bool = try await client.mutation(intent.name, with: intent.args)
        } else {
          try await client.mutation(intent.name, with: intent.args)
        }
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
    guard let order = outline.value, blocks.status != .loadingFirstPage else {
      changed?()
      return
    }
    guard blocks.failure == nil else {
      changed?()
      return
    }
    if blocks.status == .canLoadMore { blocks.loadMore() }
    let grew = blocks.status == .exhausted && !whole
    let results = blocks.results
    var start = 0
    while start < results.count, start < held.count, results[start] === held[start] { start += 1 }
    var end = 0
    while end < results.count - start, end < held.count - start,
      results[results.count - 1 - end] === held[held.count - 1 - end]
    {
      end += 1
    }
    var moved: Set<String> = []
    var arrived: Set<String> = []
    for row in results[start..<(results.count - end)] {
      arrived.insert(row.id)
      if rows[row.id] != row { moved.insert(row.id) }
      rows[row.id] = row
    }
    for row in held[start..<(held.count - end)] where !arrived.contains(row.id) {
      rows[row.id] = nil
      moved.insert(row.id)
    }
    held = results
    for (id, live) in made {
      guard let now = live.value, now != id else { continue }
      live.close()
      made[id] = nil
      if let now {
        rename(id, now)
        renamed?(id, now)
      }
    }
    let reordered = order != top
    guard !moved.isEmpty || reordered || grew || !loaded || drained else {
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
    lay()
    if !loaded { loaded = true }
    answered?(moved)
    changed?()
  }

  @ObservationIgnored private var top: [String] = []

  /// The lines the rows spell: each block once, in its parent's order, beneath a toggle only when
  /// the toggle is open; until every page answered, the order's prefix up to the first block no page
  /// held (`docs/spec/principles.yaml, Deterministic`), skipping one missing inside the lines shown.
  private func lay() {
    var laid: [Line] = []
    laid.reserveCapacity(rows.count)
    var seen: Set<String> = []
    let last = lines.last?.id
    let shown: Set<String> = whole ? [] : Set(lines.map(\.id))
    var passed = last == nil
    var ended = false
    var missing: Int?
    func walk(_ ids: [String], parent: String?, depth: Int) {
      var number = 0
      for id in ids {
        if ended { return }
        guard let row = rows[id] else {
          if !whole, !shown.contains(id) {
            missing = missing ?? laid.count
            ended = passed
          }
          continue
        }
        guard seen.insert(id).inserted else { continue }
        if id == last { passed = true }
        if row.type == "numberedListItem" {
          number = number == 0 ? Int(row.props["start"]?.number ?? 1) : number + 1
        } else {
          number = 0
        }
        let children = (row.children.blocks ?? []).filter { rows[$0] != nil }
        laid.append(Line(id: id, parent: parent, depth: depth, number: number, children: children.count))
        if !collapsed.contains(id) || row.type != "toggleListItem" {
          walk(children, parent: id, depth: depth + 1)
        }
      }
    }
    walk(top, parent: nil, depth: 0)
    if !passed, let missing { laid.removeSubrange(missing...) }
    lines = laid
  }
}
