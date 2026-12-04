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

/// A block row as `pages:blocks` returns it: a class, so the page that read it, the pages'
/// results and the body's rows share one copy of it. A private block's text and props are its
/// opened `sealed` value, its plain `content` and `props` left empty.
final class BlockRow: Decodable, Equatable, Identifiable {
  struct Children: Decodable, Equatable {
    let blocks: [String]?
  }

  private struct Sealed: Decodable {
    let content: Rich
    let props: [String: JSON]
  }

  private enum CodingKeys: String, CodingKey { case _id, type, props, content, sealed, table, children }

  let _id: String
  let type: String
  let props: [String: JSON]
  let content: Rich
  let table: JSON?
  let children: Children

  var id: String { _id }

  init(from decoder: Decoder) throws {
    let container = try decoder.container(keyedBy: CodingKeys.self)
    _id = try container.decode(String.self, forKey: ._id)
    type = try container.decode(String.self, forKey: .type)
    table = try container.decodeIfPresent(JSON.self, forKey: .table)
    children = try container.decode(Children.self, forKey: .children)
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
/// (docs/spec/fields/sealed.yaml, Blind), so each intent that reads text goes to its device-run
/// twin in `local/blocks.ts`, which reads the plaintext and stores what it computes: the head run
/// decides between two concurrent writes of one block.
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
  @ObservationIgnored private var drain: Task<Void, Never>?
  /// The block of each keystroke handed to the client and still to resolve, by the order it was typed.
  @ObservationIgnored private var keyed: [Int: String] = [:]
  @ObservationIgnored private var strokes = 0
  /// Ends once every keystroke handed to the client so far has resolved.
  @ObservationIgnored private var keys: Task<Void, Never>?
  @ObservationIgnored let space: String
  @ObservationIgnored let page: String
  /// Whether the page is in a private space, its blocks' text sealed.
  @ObservationIgnored let sealed: Bool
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
    keyed.values.contains(id) || running?.typed == id || queue.contains { $0.typed == id }
  }

  /// A keystroke: the block's input changed from `base` to `text`.
  func type(_ id: String, base: String, text: String) {
    if !sealed, drain == nil {
      key(id, args: ["id": .string(id), "text": .string(text), "base": .string(base)])
    } else if let last = queue.indices.last, queue[last].typed == id {
      queue[last].args["text"] = .string(text)
    } else {
      enqueue(
        Intent(
          name: "blocks:type", args: ["id": .string(id), "text": .string(text), "base": .string(base)],
          typed: id, since: .now, done: nil))
    }
  }

  /// Sets `key` to `value` over the UTF-16 range `from` to `to` of `base`, the text the input
  /// showed, or clears it on `.null`.
  func mark(_ id: String, from: Int, to: Int, key: String, value: JSON, base: String) {
    enqueue(
      Intent(
        name: "blocks:mark",
        args: [
          "id": .string(id), "base": .string(base), "from": .number(Double(from)), "to": .number(Double(to)),
          "key": .string(key), "value": value,
        ],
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
    frames = nil
    lay()
    answered?([id])
  }

  /// Returns once every intent sent so far has landed or failed.
  func settle() async {
    await keys?.value
    await drain?.value
  }

  /// Hands the keystroke `args` of `id` to the client now: its write's result is awaited after the
  /// ones handed over before it.
  private func key(_ id: String, args: [String: JSON]) {
    let name = "blocks:type"
    sent?(name, (try? JSON.object(args).convexEncode().utf8.count) ?? 0)
    strokes += 1
    let order = strokes
    keyed[order] = id
    saving = true
    let since = ContinuousClock.now
    let call = Task { [client] in try await client.mutation(name, with: args) }
    let before = keys
    keys = Task { [weak self] in
      let outcome = await call.result
      await before?.value
      guard let self else { return }
      keyed[order] = nil
      switch outcome {
      case .success:
        if failure != nil { failure = nil }
        committed?(since)
      case .failure(let error):
        let failed = Failure(error)
        if failed.code == .rejected { refused?(failed.message) } else { failure = failed.message }
      }
      guard keyed.isEmpty, drain == nil else { return }
      keys = nil
      saving = false
      drained = true
      answer()
    }
  }

  /// Shows a failure of an intent the editor could not send.
  func fail(_ message: String) {
    failure = message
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
    await keys?.value
    while !queue.isEmpty {
      let intent = queue.removeFirst()
      running = intent
      var send = intent.args
      var name = intent.name
      if sealed { (name, send) = Self.sealed(name, send, space: space) }
      let args = JSON.object(send)
      sent?(name, (try? args.convexEncode().utf8.count) ?? 0)
      var made: String?
      do {
        if name.hasPrefix("local/") {
          made = try await client.action(name, with: send)
        } else if name == "blocks:insert" || name == "blocks:split" {
          made = try await client.mutation(name, with: send)
        } else if name == "blocks:indent" || name == "blocks:outdent" {
          let _: Bool = try await client.mutation(name, with: send)
        } else {
          try await client.mutation(name, with: send)
        }
        if failure != nil { failure = nil }
        if intent.typed != nil { committed?(intent.since) }
      } catch {
        let failed = Failure(error)
        if failed.code == .rejected { refused?(failed.message) } else { failure = failed.message }
      }
      running = nil
      if let made { follow(made) }
      intent.done?(made)
    }
    drain = nil
    guard keyed.isEmpty else { return }
    saving = false
    drained = true
    answer()
  }

  /// A shared block's intent as a private block's: what reads the block's text runs on the device
  /// (`local/blocks.ts`), and a new block's text, marks and props are sealed, its plain ones left
  /// empty: its whole value is the insert's, as a shared block's marks are a later `blocks:edit`.
  private static func sealed(_ name: String, _ args: [String: JSON], space: String) -> (String, [String: JSON]) {
    var send = args
    send["space"] = .string(space)
    switch name {
    case "blocks:type", "blocks:mark", "blocks:set", "blocks:convert", "blocks:split", "blocks:merge":
      return ("local/" + name, send)
    case "blocks:insert":
      let text = args["text"] ?? .string("")
      let props = args["props"] ?? .object([:])
      let marks = args["marks"] ?? .array([])
      send["text"] = .string("")
      send["props"] = .object([:])
      send["marks"] = nil
      send["sealed"] = .object(["content": .object(["text": text, "marks": marks]), "props": props])
      return (name, send)
    default:
      return (name, args)
    }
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
    for (order, id) in keyed where id == old { keyed[order] = new }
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
      if was != row { moved.insert(row.id) }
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
