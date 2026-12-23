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

/// A block row as `pages:blocks` returns it: a class, so the page that read it, the pages'
/// results and the body's rows share one copy of it. A private block this device cannot open reads
/// as `lockedText` (docs/spec/fields/sealed.yaml, Delivered).
final class BlockRow: Decodable, Equatable, Identifiable {
  private enum CodingKeys: String, CodingKey { case _id, parent, nested, key, type, props, content, table }

  let _id: String
  /// The id of the block this one is beneath, nil at the page's top level.
  let parent: String?
  /// Whether a block is beneath this one, so its level is read (`pages:blocks` under its id).
  let nested: Bool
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
    parent = try container.decodeIfPresent(String.self, forKey: .parent)
    nested = try container.decodeIfPresent(Bool.self, forKey: .nested) ?? false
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
      || (a._id == b._id && a.parent == b.parent && a.nested == b.nested && a.key == b.key && a.type == b.type
        && a.props == b.props && a.content == b.content && a.table == b.table)
  }
}

/// A block as the editor lays it out: its row, how deep it sits, and its place in a numbered list.
struct Line: Equatable {
  /// The key the block was made under.
  let id: String
  /// The block's id, as its level's rows name it.
  let block: String
  /// The key of the block this one is beneath.
  let parent: String?
  let depth: Int
  let number: Int
  let children: Int
}

/// A page's body as its rows, read a level at a time as `demos/notes/lib/outline.ts` reads it (the
/// page's top level, and the level beneath each block whose row is `nested`), each level a page at a
/// time in its order, and the writes the editor makes to it: each a function of `blocks.ts`, handed to the
/// client as the editor asks, as `demos/notes/lib/blocks.ts` hands them on web. The client runs a
/// device's writes in the order they were made and keeps each from its call
/// (docs/spec/principles.yaml, NoLoss), so a write always meets the text the one before it left. A
/// structural write lays its rows through its optimistic update (`Laid`) in the same turn, so the
/// block it makes is in the lines before the call returns. A keystroke is one `blocks:type` of the
/// edit from the text the input showed (`base`) to what it shows, which the handler lays onto the
/// text as its run reads it; a mark is one `blocks:mark` over a range of the text the input
/// showed. The device holds no text of its own to lay an edit on. A private block's write is the
/// same call, its text sealed to the space by the client and the value computed on the device that
/// opens it (docs/spec/fields/sealed.yaml, Call). Toward the editor every block is named by the key
/// it was made under, which stays as its row moves from the optimistic copy to the row its run
/// lands.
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
  /// The key of each held row, by its id.
  @ObservationIgnored private var keys: [String: String] = [:]
  @ObservationIgnored private(set) var lines: [Line] = []
  @ObservationIgnored private(set) var collapsed: Set<String> = []
  /// Keystrokes still with the client, counted by block.
  @ObservationIgnored private var keyed: [String: Int] = [:]
  @ObservationIgnored let space: String
  @ObservationIgnored let page: String
  @ObservationIgnored private let client: ConvexClient
  /// Times each keystroke to its commit and weighs each write's arguments, in a Bench build.
  @ObservationIgnored private let perf: Perf?
  /// The levels read, by the id of the block each is beneath, nil for the top level.
  @ObservationIgnored private var levels: [String?: Level] = [:]
  @ObservationIgnored private var files: [String: (live: Live<String?>, watch: Task<Void, Never>)] = [:]
  /// One level: its pages, and what the last read met of them (a read looks up only the rows between
  /// the first and last that differ, and lays again only when the ids moved other than by a page
  /// landing at the end of a level still loading).
  private struct Level {
    let pages: Pages<BlockRow>
    var held: [BlockRow] = []
    var ids: [String] = []
    var done = false
  }
  /// How many held rows, across the levels, have the level beneath the block of each id read.
  @ObservationIgnored private var wanting: [String: Int] = [:]
  /// Each level's answers the rows were last read at.
  @ObservationIgnored private var readAt: [String?: Int]?
  @ObservationIgnored private var transitions: AnyCancellable?
  /// Inputs held back while typing reconcile with the read after their last write
  /// (docs/spec/mutations/settlement.yaml, Answered).
  @ObservationIgnored private var settling = Set<String>()

  init(client: ConvexClient, space: String, page: String, perf: Perf? = nil) {
    self.client = client
    self.perf = perf
    self.space = space
    self.page = page
    levels[nil] = Level(pages: open(nil))
    transitions = client.watchTransitions().sink { [weak self] in
      MainActor.assumeIsolated { self?.transitioned() }
    }
  }

  var readFailed: Failure? { levels.values.lazy.compactMap(\.pages.failed).first }

  private func open(_ parent: String?) -> Pages<BlockRow> {
    Pages(client, "pages:blocks", ["id": page, "parent": parent], numItems: Lists.page)
  }

  func reopen() {
    for level in levels.values { level.pages.reopen() }
  }

  func close() {
    for level in levels.values { level.pages.close() }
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

  /// Stores `picture` through Convex's upload flow (`files:generateUploadUrl`, then a POST of its
  /// bytes) and places it as an image block keyed `token`, under `parent` after `after`, online or
  /// offline. `blocks:image` seals a private space's file (docs/spec/fields/sealed.yaml, File).
  func attach(_ picture: Picture, token: String, parent: JSON, after: JSON) {
    Task { @MainActor [weak self, client, space, page] in
      do {
        let url: String = try await client.mutation("files:generateUploadUrl")
        let storage = try await client.upload(picture.data, to: url, contentType: picture.type)
        self?.post(
          "blocks:image",
          [
            "space": .string(space), "page": .string(page), "token": .string(token), "key": .string(token),
            "parent": parent, "after": after, "file": .string(storage), "type": .string("image"),
            "props": .object([
              "backgroundColor": .string("default"), "caption": .string(""), "height": .number(picture.height),
              "name": .string(picture.name), "previewWidth": .number(picture.width), "showPreview": .bool(true),
              "textAlignment": .string("left"), "url": .string("/__convex_embedded/file/" + token),
              "width": .number(picture.width),
            ]),
          ])
      } catch {
        self?.failures[nil] = Failure(error)
      }
    }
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
    return (levels[row._id]?.ids ?? []).compactMap { keys[$0] }
  }

  /// A write's arguments with the space its sealed arguments are sealed to, for the functions
  /// that name it (docs/spec/fields/sealed.yaml, Call).
  private func spaced(_ name: String, _ args: [String: JSON]) -> [String: JSON] {
    let named = ["blocks:type", "blocks:mark", "blocks:convert", "blocks:split", "blocks:insert", "blocks:edit", "blocks:cell"]
    guard named.contains(name) else { return args }
    var send = args
    send["space"] = .string(space)
    return send
  }

  /// Reads the rows once the transition that moved a read reached every subscription, so the read
  /// sees every level at the same change (docs/spec/runtime/swift.yaml, Handed).
  private func transitioned() {
    // Each level's pages read this transition too; reading them first keeps every level at it
    // whichever sink the client runs first.
    for level in levels.values { level.pages.transitioned() }
    let now = levels.mapValues(\.pages.answers)
    guard now != readAt else { return }
    readAt = now
    read()
  }

  /// What a read rewrote of one level: its rows from `start` to the last `end` it left in place,
  /// which the level held and its pages now answer in their stead.
  @MainActor private struct Span {
    let start: Int
    let end: Int

    /// The span of `level` that `results` rewrote: only the rows its pages rewrote since the last
    /// read are compared, by identity from each end.
    init(_ level: Level, _ results: [BlockRow]) {
      var start = min(level.pages.take(), level.held.count)
      while start < results.count, start < level.held.count, results[start] === level.held[start] { start += 1 }
      var end = 0
      while end < results.count - start, end < level.held.count - start,
        results[results.count - 1 - end] === level.held[level.held.count - 1 - end]
      {
        end += 1
      }
      self.start = start
      self.end = end
    }

    func range(_ count: Int) -> Range<Int> { start..<(count - end) }
  }

  /// Whether a level is read beneath `row`: a block still under its optimistic id has none yet.
  private static func nests(_ row: BlockRow) -> Bool {
    row.nested && !row._id.hasPrefix("optimistic:")
  }

  private func want(_ id: String, _ by: Int) {
    let count = wanting[id, default: 0] + by
    wanting[id] = count == 0 ? nil : count
  }

  /// Opens the level beneath each block a read brought whose row is `nested`, and closes each level
  /// whose block no longer is, the levels beneath it with it. Only the spans the read rewrote are
  /// counted, so a page landing costs its own rows. The rows a closed level held leave with it,
  /// unless another level holds them.
  private func follow(_ spans: [String?: Span], _ answered: [String?: [BlockRow]]) -> [BlockRow] {
    var touched: Set<String> = []
    for (parent, span) in spans {
      guard let level = levels[parent], let results = answered[parent] else { continue }
      for row in level.held[span.range(level.held.count)] where Self.nests(row) {
        want(row._id, -1)
        touched.insert(row._id)
      }
      for row in results[span.range(results.count)] where Self.nests(row) {
        want(row._id, 1)
        touched.insert(row._id)
      }
    }
    var left: [BlockRow] = []
    var closing = touched.filter { wanting[$0] == nil }
    while let id = closing.popFirst() {
      guard let level = levels.removeValue(forKey: id) else { continue }
      level.pages.close()
      left += level.held
      for row in answered[id] ?? level.held where Self.nests(row) {
        want(row._id, -1)
        if wanting[row._id] == nil { closing.insert(row._id) }
      }
    }
    for id in touched where wanting[id] != nil && levels[id] == nil { levels[id] = Level(pages: open(id)) }
    return left
  }

  /// The rows as they now stand, once the top level's first page answered, each later page of any
  /// level growing them as it lands. A read costs the rows its pages rewrote, never the rows held.
  private func read() {
    guard let top = levels[nil], top.pages.status != .loadingFirstPage, !levels.values.contains(where: \.pages.broken)
    else { return }
    let was = head
    for level in levels.values where level.pages.status == .canLoadMore { level.pages.loadMore() }
    let answered = levels.mapValues(\.pages.results)
    var spans: [String?: Span] = [:]
    for (parent, level) in levels { spans[parent] = Span(level, answered[parent] ?? []) }
    let left = follow(spans, answered)
    var relay = false
    var moved: Set<String> = []
    var arrived: Set<String> = []
    var added: [String] = []
    var departed = left
    var grown: [String] = []
    var resumed = false
    for parent in Array(levels.keys) {
      guard var level = levels.removeValue(forKey: parent) else { continue }
      let results = answered[parent] ?? level.pages.results
      let span = spans[parent] ?? Span(level, results)
      let held = span.range(level.held.count)
      let read = span.range(results.count)
      departed += level.held[held]
      for row in results[read] {
        arrived.insert(row.id)
        keys[row._id] = row.key
        let was = rows.updateValue(row, forKey: row.id)
        if was != row { moved.insert(row.id) }
        if let was, was._id == row._id {
          if seen.contains(row._id),
            was.type != row.type || was.props["start"] != row.props["start"] || was.nested != row.nested
          {
            relay = true
          }
        } else {
          added.append(row._id)
        }
      }
      let fresh = results[read].map(\._id)
      let shifted = !level.ids[held].elementsEqual(fresh)
      let done = level.pages.status == .exhausted
      if shifted || done != level.done {
        let rest = level.ids[held.upperBound...]
        if !level.done, (fresh + rest).starts(with: level.ids[held] + rest) {
          resumed = true
          if let parent, shifted { grown.append(parent) }
        } else if parent.map(seen.contains) ?? true {
          relay = true
        }
      }
      level.held.replaceSubrange(held, with: results[read])
      level.ids.replaceSubrange(held, with: fresh)
      level.done = done
      levels[parent] = level
    }
    // A row a level left stays while another level holds it: a move lands in one level's answer
    // and leaves the other's in its own. A copy another replaced (its optimistic id) just goes.
    let gone = departed.filter { rows[$0.id]?._id == $0._id && !arrived.contains($0.id) }
    let kept = gone.isEmpty ? [] : Set(levels.values.flatMap { $0.held.map(\.id) })
    for row in departed where rows[row.id]?._id != row._id { keys[row._id] = nil }
    for row in gone where !kept.contains(row.id) {
      rows[row.id] = nil
      keys[row._id] = nil
      moved.insert(row.id)
      relay = true
    }
    let grew = !whole && levels.values.allSatisfy(\.done)
    for id in settling where !typing(id) { moved.insert(id) }
    settling.subtract(moved)
    guard !moved.isEmpty || relay || grew || resumed || !loaded else { return }
    if grew { coverage = .whole }
    if relay || !loaded { frames = nil }
    if frames != nil {
      for parent in grown {
        guard let at = placed[parent], at < lines.count else { continue }
        let line = lines[at]
        lines[at] = Line(
          id: line.id, block: line.block, parent: line.parent, depth: line.depth, number: line.number,
          children: levels[parent]?.ids.count ?? 0)
        moved.insert(line.id)
      }
    }
    if frames == nil || !added.isEmpty || resumed || grew { lay() }
    if !loaded { coverage = .prefix }
    editor?.answer(moved)
    if head != was || head.map(moved.contains) == true { editor?.lead.render() }
  }

  /// The page's first top-level block when it is a paragraph: the second line of the lead field,
  /// which the editor's list leaves out.
  var head: String? {
    guard let first = levels[nil]?.ids.first, let row = row(at: first), row.type == "paragraph" else { return nil }
    return row.key
  }

  /// The held row named by `id`.
  private func row(at id: String) -> BlockRow? {
    keys[id].flatMap { rows[$0] }
  }

  private struct Frame {
    /// The id of the block whose level this walks, nil for the top level.
    let level: String?
    /// The key of that block.
    let parent: String?
    let depth: Int
    var at = 0
    var number = 0
  }

  /// Where the last walk stopped, at the end of the first level not every page of which has
  /// loaded; nil when the next walk starts over.
  @ObservationIgnored private var frames: [Frame]?
  @ObservationIgnored private var seen: Set<String> = []
  /// The line of each laid block, by id.
  @ObservationIgnored private var placed: [String: Int] = [:]
  /// How many walks started over: lines another walk has not restarted only grow at their end.
  @ObservationIgnored private(set) var walks = 0

  /// The lines the levels spell: each block once, in its level's order, beneath a toggle only when
  /// the toggle is open; until every page answered, the prefix up to the end of the first level
  /// still loading (`docs/spec/principles.yaml, Deterministic`). A level that grows only at its end
  /// resumes the walk where it stopped.
  private func lay() {
    let resumed = frames
    var walk = resumed ?? [Frame(level: nil, parent: nil, depth: 0)]
    var laid: [Line] = []
    if resumed == nil {
      laid.reserveCapacity(rows.count)
      seen.removeAll(keepingCapacity: true)
      placed.removeAll(keepingCapacity: true)
      walks += 1
    } else {
      swap(&laid, &lines)
    }
    while let inner = walk.indices.last {
      let level = levels[walk[inner].level]
      let ids = level?.ids ?? []
      guard walk[inner].at < ids.count else {
        if level?.done != true { break }
        walk.removeLast()
        continue
      }
      let id = ids[walk[inner].at]
      walk[inner].at += 1
      guard let row = row(at: id), seen.insert(id).inserted else { continue }
      if row.type == "numberedListItem" {
        walk[inner].number = walk[inner].number == 0 ? Int(row.props["start"]?.number ?? 1) : walk[inner].number + 1
      } else {
        walk[inner].number = 0
      }
      let frame = walk[inner]
      let open = row.nested && !id.hasPrefix("optimistic:")
      placed[id] = laid.count
      laid.append(
        Line(
          id: row.key, block: id, parent: frame.parent, depth: frame.depth, number: frame.number,
          children: open ? (levels[id]?.ids.count ?? 0) : 0))
      if open, !collapsed.contains(row.key) || row.type != "toggleListItem" {
        walk.append(Frame(level: id, parent: row.key, depth: frame.depth + 1))
      }
    }
    frames = walk
    lines = laid
  }
}
