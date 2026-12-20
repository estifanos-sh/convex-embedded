import Combine
import ConvexEmbedded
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
/// `demos/notes/lib/rich.ts`'s, which each intent's `ctx.open` runs (docs/spec/fields/sealed.yaml,
/// Opened).
struct Rich: Decodable, Equatable {
  var text: String
  var marks: [Mark]

  var json: JSON {
    .object(["text": .string(text), "marks": .array(marks.map(\.json))])
  }
}

/// One of a page's block orders as `pages:outline` returns it: the page's top level when it names
/// no `parent`, else the children of `parent`.
struct OrderRow: Decodable, Equatable {
  let parent: String?
  let blocks: [String]
}

/// A block row as `pages:blocks` returns it: a class, so the page that read it, the pages'
/// results and the body's rows share one copy of it. A private block this device cannot open reads
/// as `lockedText` (docs/spec/fields/sealed.yaml, Delivered).
final class BlockRow: Decodable, Equatable, Identifiable {
  private enum CodingKeys: String, CodingKey { case _id, key, type, props, content, table }

  let _id: String
  /// The key the block was made under, which every write to it names it by.
  let key: String
  let type: String
  let props: [String: JSON]
  let content: Rich
  let table: JSON?

  /// The key, which names the block through the move from its optimistic copy to its landed row.
  var id: String { key }

  init(from decoder: Decoder) throws {
    let container = try decoder.container(keyedBy: CodingKeys.self)
    _id = try container.decode(String.self, forKey: ._id)
    key = try container.decode(String.self, forKey: .key)
    type = try container.decode(String.self, forKey: .type)
    table = try container.decodeIfPresent(JSON.self, forKey: .table)
    let content = try container.decode(Sealed<Rich>.self, forKey: .content)
    let props = try container.decode(Sealed<[String: JSON]>.self, forKey: .props)
    if case .open(let rich) = content, case .open(let fields) = props {
      self.content = rich
      self.props = fields
    } else {
      self.content = Rich(text: lockedText, marks: [])
      self.props = [:]
    }
  }

  static func == (a: BlockRow, b: BlockRow) -> Bool {
    a === b
      || (a._id == b._id && a.key == b.key && a.type == b.type && a.props == b.props && a.content == b.content
        && a.table == b.table)
  }
}

/// A block as the editor lays it out: its row, how deep it sits, and its place in a numbered list.
struct Line: Equatable {
  /// The key the block was made under.
  let id: String
  /// The id the page's orders name the block by.
  let block: String
  /// The key of the block this one is beneath.
  let parent: String?
  let depth: Int
  let number: Int
  let children: Int
}

/// A page's body as its rows, read a page at a time and laid out by the page's and each block's
/// order, and the writes the editor makes to it: each a function of `blocks.ts`, handed to the
/// client as the editor asks, as `demos/notes/lib/blocks.ts` hands them on web. The client runs a
/// device's writes in the order they were made and keeps each from its call
/// (docs/spec/principles.yaml, NoLoss), so a write always meets the text the one before it left. A
/// structural write lays its rows through its optimistic update (`Laid`) in the same turn, so the
/// block it makes is in the lines before the call returns. A keystroke is one `blocks:type` of the
/// edit from the text the input showed (`base`) to what it shows, which the handler lays onto the
/// text as its run reads it; a mark is one `blocks:mark` over a range of the text the input
/// showed. The device holds no text of its own to lay an edit on: a read can predate a write still
/// landing. A private block's write is the same call, its text sealed to the space by the client
/// and the value computed on the device that opens it (docs/spec/fields/sealed.yaml, Call). Toward
/// the editor every block is named by the key it was made under, which stays as its row moves from
/// the optimistic copy to the row its run lands.
@MainActor @Observable
final class Body {
  private enum Coverage { case asked, prefix, whole }
  private var coverage = Coverage.asked
  var loaded: Bool { coverage != .asked }
  var whole: Bool { coverage == .whole }
  /// Where the writes stand: none to resolve, or `count` with the client, `last` ending once every
  /// one handed so far resolved.
  private enum Pipeline {
    case idle
    case handed(count: Int, last: Task<Void, Never>)
  }

  private var pipeline: Pipeline = .idle
  /// A nil key names a page-wide write rather than a block's keystroke.
  private var failures: [String?: Failure] = [:]
  var failure: Failure? { failures[nil] ?? failures.keys.compactMap { $0 }.min().flatMap { failures[$0] } }
  /// The editor showing this body, told in the same turn each time the reads answer, with the
  /// blocks whose rows changed; its lead field is told when the head, or the head's row, changed.
  /// Observed, so a drill waits for it; held weakly, as the editor holds this body.
  var editor: EditorController? {
    get { shown.editor }
    set { shown = Shown(editor: newValue) }
  }
  private struct Shown { weak var editor: EditorController? }
  private var shown = Shown()
  /// The rows by the key each block was made under.
  @ObservationIgnored private(set) var rows: [String: BlockRow] = [:]
  /// The key of each held row, by the id the page's orders name it by.
  @ObservationIgnored private var keys: [String: String] = [:]
  /// The pages' rows the last read met: a read looks up only those between the first and last that differ.
  @ObservationIgnored private var held: [BlockRow] = []
  @ObservationIgnored private(set) var lines: [Line] = []
  @ObservationIgnored private(set) var collapsed: Set<String> = []
  /// Keystrokes still with the client, counted by block.
  @ObservationIgnored private var keyed: [String: Int] = [:]
  @ObservationIgnored let space: String
  @ObservationIgnored let page: String
  /// Whether the page is in a private space, whose files this device does not store yet.
  @ObservationIgnored let sealed: Bool
  @ObservationIgnored private let client: ConvexClient
  /// Times each keystroke to its commit and weighs each write's arguments, in a Bench build.
  @ObservationIgnored private let perf: Perf?
  @ObservationIgnored private let outline: Live<[OrderRow]>
  @ObservationIgnored private let blocks: Pages<BlockRow>
  @ObservationIgnored private var files: [String: (live: Live<String?>, watch: Task<Void, Never>)] = [:]
  /// The outline's and the pages' answers the rows were last read at.
  private struct Seen: Equatable {
    let outline: Int
    let blocks: Int
  }
  @ObservationIgnored private var readAt: Seen?
  @ObservationIgnored private var transitions: AnyCancellable?
  /// Inputs held back while typing reconcile with the read after their last write
  /// (docs/spec/mutations/settlement.yaml, Answered).
  @ObservationIgnored private var settling = Set<String>()

  init(client: ConvexClient, space: String, page: String, sealed: Bool, perf: Perf? = nil) {
    self.client = client
    self.perf = perf
    self.space = space
    self.page = page
    self.sealed = sealed
    outline = Live(client, "pages:outline", ["id": page])
    blocks = Pages(client, "pages:blocks", ["id": page], numItems: Lists.page)
    transitions = client.watchTransitions().sink { [weak self] in
      MainActor.assumeIsolated { self?.transitioned() }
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
    for held in files.values { held.watch.cancel() }
    files.removeAll()
  }

  /// Whether a keystroke into the block keyed `key` is still to be written: its input is ahead of its row.
  func typing(_ key: String) -> Bool {
    keyed[key] != nil
  }

  /// A keystroke: the input of the block keyed `block` changed from `base` to `text`.
  func type(_ block: String, base: String, text: String) {
    write("blocks:type", ["block": .string(block), "text": .string(text), "base": .string(base)], typed: block)
  }

  /// Sets `key` to `value` over the UTF-16 range `from` to `to` of `base`, the text the input of the
  /// block keyed `block` showed, or clears it on `.null`.
  func mark(_ block: String, from: Int, to: Int, key: String, value: JSON, base: String) {
    post(
      "blocks:mark",
      [
        "block": .string(block), "base": .string(base), "from": .number(Double(from)), "to": .number(Double(to)),
        "key": .string(key), "value": value,
      ])
  }

  /// Where the file attached under `token` is read from, once `files:resolve` has answered: a
  /// `file://` URL while its bytes are only on this device.
  func file(_ token: String) -> URL? {
    if let held = files[token] { return held.live.value.flatMap { $0 }.flatMap(URL.init(string:)) }
    let live = Live<String?>(client, "files:resolve", ["token": token])
    let watch = observing({ _ = live.state }) { [weak self] in
      guard let self else { return }
      let path = "/" + token
      editor?.answer(Set(rows.values.filter { $0.props["url"]?.string?.hasSuffix(path) == true }.map(\.id)))
    }
    files[token] = (live, watch)
    return nil
  }

  /// Hands the write `name` to the client now, its optimistic update `laid` laying its rows before
  /// this returns.
  func post(_ name: String, _ args: [String: JSON], laid: Laid.Update? = nil) {
    write(name, args, laid: laid)
  }

  /// `blocks:insert`: a block of `text` made under `key`, under the block keyed `parent` (the body
  /// when nil) after the one keyed `after` (first when nil).
  func insert(parent: String?, after: String?, key: String, type: String, props: [String: JSON], text: String) {
    post(
      "blocks:insert",
      [
        "page": .string(page), "parent": parent.map(JSON.string) ?? .null, "after": after.map(JSON.string) ?? .null,
        "key": .string(key), "type": .string(type), "props": .object(props), "text": .string(text),
      ],
      laid: Laid.inserted(
        space: space, page: page, parent: parent, after: after, key: key, type: type, props: props, text: text))
  }

  /// `blocks:split`: Enter at `at` of `base` in the block keyed `block`; the block after it, made
  /// under `key`, takes `type`, `props` and the text after `at`.
  func split(_ block: String, at: Int, key: String, type: String, props: [String: JSON], base: String) {
    post(
      "blocks:split",
      [
        "block": .string(block), "at": .number(Double(at)), "key": .string(key), "type": .string(type),
        "props": .object(props), "base": .string(base),
      ],
      laid: Laid.parted(page: page, from: block, at: at, key: key, type: type, props: props, base: base))
  }

  /// `blocks:merge`: the block keyed `block` joins the end of the one keyed `into`.
  func merge(_ block: String, into: String) {
    post(
      "blocks:merge", ["block": .string(block), "into": .string(into)],
      laid: Laid.merged(page: page, from: block, to: into))
  }

  /// `blocks:convert`: the block keyed `block` becomes `type` with `props`, `strip` leaving its text.
  func convert(_ block: String, type: String, props: [String: JSON], strip: String) {
    post(
      "blocks:convert",
      ["block": .string(block), "type": .string(type), "props": .object(props), "strip": .string(strip)],
      laid: Laid.converted(page: page, key: block, type: type, props: props, strip: strip))
  }

  /// Shows or hides a toggle's children.
  func fold(_ id: String) {
    if collapsed.remove(id) == nil { collapsed.insert(id) }
    frames = nil
    lay()
    editor?.answer([id])
  }

  /// Returns once every write handed so far has landed or failed.
  func settle() async {
    guard case .handed(_, let last) = pipeline else { return }
    await last.value
  }

  /// Hands `name` to the client in this turn: a mutation with its optimistic update laid before
  /// the call first waits, an action of the device's own once the writes before it resolved, as
  /// it reads their rows. Its result is awaited after the ones handed over before it; `typed`
  /// names the block a keystroke wrote.
  private func write(_ name: String, _ args: [String: JSON], typed: String? = nil, laid: Laid.Update? = nil) {
    let args = spaced(name, args)
    perf?.wrote(name, (try? JSON.object(args).convexEncode().utf8.count) ?? 0)
    let since = ContinuousClock.now
    if let typed { keyed[typed, default: 0] += 1 }
    let (count, before): (Int, Task<Void, Never>?) =
      if case .handed(let count, let last) = pipeline { (count, last) } else { (0, nil) }
    let call = Task.immediate { @MainActor [client] () -> Result<JSON, Error> in
      do {
        if name.hasPrefix("local/") {
          await before?.value
          return .success(try await client.action(name, with: args))
        }
        if let laid { return .success(try await client.mutation(name, with: args, optimisticUpdate: laid)) }
        return .success(try await client.mutation(name, with: args))
      } catch {
        return .failure(error)
      }
    }
    pipeline = .handed(
      count: count + 1,
      last: Task { @MainActor [weak self] in
        let outcome = await call.value
        await before?.value
        self?.wrote(outcome, typed: typed, since: since)
      })
  }

  private func wrote(_ outcome: Result<JSON, Error>, typed: String?, since: ContinuousClock.Instant) {
    if let typed {
      keyed[typed]? -= 1
      if keyed[typed] == 0 {
        keyed[typed] = nil
        settling.insert(typed)
      }
    }
    switch outcome {
    case .success:
      if failures[typed] != nil { failures[typed] = nil }
      if typed != nil { perf?.record(.keystroke, since: since) }
    case .failure(let error):
      failures[typed] = Failure(error)
    }
    guard case .handed(let count, let last) = pipeline else { return }
    guard count == 1 else {
      pipeline = .handed(count: count - 1, last: last)
      return
    }
    pipeline = .idle
    read()
  }

  /// Shows a failure of a write the editor could not make.
  func fail(_ message: String) {
    failures[nil] = Failure(message: message)
  }

  func retry() {
    if !failures.isEmpty { failures = [:] }
    reopen()
  }

  /// `key` when the page holds the block keyed `key`, `.null` for none (the body's place); nil
  /// when the page holds no such block.
  func named(_ key: String?) -> JSON? {
    guard let key else { return .null }
    return rows[key].map { .string($0.key) }
  }

  /// The keys of the children of the block keyed `key`, in its order.
  func children(of key: String) -> [String] {
    guard let row = rows[key] else { return [] }
    return (nested[row._id] ?? []).compactMap { keys[$0] }
  }

  /// A write's arguments with the space its sealed arguments are sealed to, for the functions
  /// that name it (docs/spec/fields/sealed.yaml, Call).
  private func spaced(_ name: String, _ args: [String: JSON]) -> [String: JSON] {
    let named = ["blocks:type", "blocks:mark", "blocks:convert", "blocks:split", "blocks:insert", "blocks:edit"]
    guard named.contains(name) else { return args }
    var send = args
    send["space"] = .string(space)
    return send
  }

  /// Reads the rows once the transition that moved a read reached every subscription, so the read
  /// sees the outline and the pages at the same change (docs/spec/runtime/swift.yaml, Handed).
  private func transitioned() {
    let now = Seen(outline: outline.answers, blocks: blocks.answers)
    guard now != readAt else { return }
    readAt = now
    read()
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
    for row in held[start..<(held.count - end)] { keys[row._id] = nil }
    for row in results[start..<(results.count - end)] {
      arrived.insert(row.id)
      keys[row._id] = row.key
      let was = rows.updateValue(row, forKey: row.id)
      if was != row { moved.insert(row.id) }
      if let was, was._id == row._id {
        if seen.contains(row._id),
          was.type != row.type || was.props["start"] != row.props["start"]
        {
          relay = true
        }
      } else {
        added.append(row._id)
        if holes.contains(row._id) { relay = true }
      }
    }
    for row in held[start..<(held.count - end)] where !arrived.contains(row.id) {
      rows[row.id] = nil
      moved.insert(row.id)
      relay = true
    }
    held.replaceSubrange(start..<(held.count - end), with: results[start..<(results.count - end)])
    for id in settling where !typing(id) { moved.insert(id) }
    settling.subtract(moved)
    guard !moved.isEmpty || relay || grew || !loaded else { return }
    if grew { coverage = .whole }
    top = order
    if relay || !loaded { frames = nil }
    if frames != nil {
      for id in added {
        guard let at = owed.removeValue(forKey: id), at < lines.count else { continue }
        let line = lines[at]
        lines[at] = Line(
          id: line.id, block: line.block, parent: line.parent, depth: line.depth, number: line.number,
          children: line.children + 1)
        moved.insert(line.id)
      }
    }
    if frames == nil || !added.isEmpty || grew { lay() }
    if !loaded { coverage = .prefix }
    editor?.answer(moved)
    if head != was || head.map(moved.contains) == true { editor?.lead.render() }
  }

  @ObservationIgnored private var top: [String] = []

  /// The page's first top-level block when it is a paragraph: the second line of the lead field,
  /// which the editor's list leaves out.
  var head: String? {
    guard let first = top.first, let row = row(at: first), row.type == "paragraph" else { return nil }
    return row.key
  }
  /// Each block's children, by the outline's rows: ids, as the orders name blocks.
  @ObservationIgnored private var nested: [String: [String]] = [:]
  /// The outline answer `nested` was read from.
  @ObservationIgnored private var outlined = 0

  /// The held row the orders name by `id`.
  private func row(at id: String) -> BlockRow? {
    keys[id].flatMap { rows[$0] }
  }

  private struct Frame {
    let ids: [String]
    /// The key of the block the ids are the children of.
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
      if !whole { shown = Set(lines.map(\.block)) }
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
      guard let row = row(at: id) else {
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
      if row.key == last { passed = true }
      if row.type == "numberedListItem" {
        walk[inner].number = walk[inner].number == 0 ? Int(row.props["start"]?.number ?? 1) : walk[inner].number + 1
      } else {
        walk[inner].number = 0
      }
      let ids = nested[id] ?? []
      var children = 0
      for child in ids {
        if self.row(at: child) != nil { children += 1 } else { owed[child] = laid.count }
      }
      let frame = walk[inner]
      laid.append(
        Line(
          id: row.key, block: id, parent: frame.parent, depth: frame.depth, number: frame.number, children: children))
      if !collapsed.contains(row.key) || row.type != "toggleListItem" {
        walk.append(Frame(ids: ids, parent: row.key, depth: frame.depth + 1))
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
