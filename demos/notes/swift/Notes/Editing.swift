import ConvexMobile
import Foundation
import Observation

/// A document's title as the field shows it, each keystroke written by `documents:editTitle` as
/// the edit from what the field showed before, as the web and Expo demos write it
/// (`demos/notes/lib/title.ts`). A keystroke typed while a write runs is written once that write
/// commits, so writes never overlap and the latest text always lands.
@MainActor @Observable
final class Title {
  private(set) var draft = ""
  private(set) var saving = false
  private(set) var failure: String?
  @ObservationIgnored var committed: ((ContinuousClock.Instant) -> Void)?
  @ObservationIgnored private var desired: (next: String, base: String?, since: ContinuousClock.Instant)?
  /// The base of a write that failed: the draft it was typed over is still unwritten.
  @ObservationIgnored private var failedBase: String??
  @ObservationIgnored private var drain: Task<Void, Never>?
  @ObservationIgnored private let edit: (_ base: String?, _ next: String) async throws -> Void

  init(edit: @escaping (_ base: String?, _ next: String) async throws -> Void) {
    self.edit = edit
  }

  /// A keystroke: the field now shows `next`.
  func type(_ next: String) {
    guard next != draft else { return }
    let base = draft
    draft = next
    write(next, base: base)
  }

  /// A read of the title, shown unless a typed value is still to be written.
  func read(_ title: String) {
    if !saving && failedBase == nil && title != draft { draft = title }
  }

  func retry() {
    write(draft, base: nil)
  }

  /// Returns once every keystroke typed so far is committed or has failed.
  func settle() async {
    await drain?.value
  }

  private func write(_ next: String, base: String?) {
    let from = failedBase ?? base
    failedBase = nil
    if failure != nil { failure = nil }
    desired = (next, desired?.base ?? from, desired?.since ?? .now)
    guard drain == nil else { return }
    saving = true
    drain = Task { [weak self] in await self?.run() }
  }

  private func run() async {
    while let job = desired {
      desired = nil
      do {
        try await edit(job.base, job.next)
        committed?(job.since)
      } catch {
        desired = nil
        failedBase = .some(job.base)
        failure = describe(error)
      }
    }
    drain = nil
    saving = false
  }
}

/// A block row as `documents:blocks` returns it.
struct BlockRow: Decodable, Equatable, Identifiable {
  struct Rich: Codable, Equatable {
    var text: String
    var marks: [JSON]
  }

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

  /// Whether the editor shows this block as a line: a block of text, not a table or a file.
  var line: Bool {
    table == nil && !["image", "video", "audio", "file"].contains(type)
  }
}

/// A document's body as one text, a line per top-level block of text. Each keystroke is written
/// by `documents:saveBody`, as the web editor writes it: every block the editor shows, each named
/// by its row and marked with the text it last read, the blocks it removed, and the order it
/// last read. Blocks the editor cannot show as text (a table, a file, a nested block) are written
/// back as they are, beside the line before them.
@MainActor @Observable
final class Body {
  private struct Line {
    var id: String?
    let key: String
    var text: String
  }

  private(set) var text = ""
  private(set) var loaded = false
  private(set) var saving = false
  private(set) var failure: String?
  /// How many blocks the body holds that the editor shows only on the web.
  private(set) var hidden = 0
  @ObservationIgnored var committed: ((ContinuousClock.Instant) -> Void)?
  @ObservationIgnored var changed: (() -> Void)?
  @ObservationIgnored private var lines: [Line] = []
  /// The blocks kept beside each line, by the line's key; `""` holds those before the first.
  @ObservationIgnored private var anchored: [String: [String]] = [:]
  @ObservationIgnored private var rows: [String: BlockRow] = [:]
  @ObservationIgnored private var baseOrder: [String] = []
  @ObservationIgnored private var baseText: [String: String] = [:]
  @ObservationIgnored private var shown: Set<String> = []
  @ObservationIgnored private var since: ContinuousClock.Instant?
  @ObservationIgnored private var drain: Task<Void, Never>?
  @ObservationIgnored private let client: ConvexClient
  @ObservationIgnored private let documentId: String
  @ObservationIgnored private let outline: Live<[String]>
  @ObservationIgnored private let blocks: Pages<BlockRow>

  init(client: ConvexClient, documentId: String) {
    self.client = client
    self.documentId = documentId
    outline = Live(client, "documents:outline", ["id": documentId])
    blocks = Pages(client, "documents:blocks", ["id": documentId], numItems: 64)
    outline.changed = { [weak self] in self?.answered() }
    blocks.changed = { [weak self] in self?.answered() }
  }

  /// Whether the body's reads failed, and why.
  var readFailure: String? { outline.failure ?? blocks.failure }

  func reopen() {
    outline.reopen()
    blocks.reopen()
  }

  func close() {
    outline.close()
    blocks.close()
  }

  /// The editor now shows `next`: the lines are matched to the blocks they were, and written.
  func edit(_ next: String) {
    guard next != text else { return }
    let new = next.components(separatedBy: "\n")
    let old = lines
    var prefix = 0
    while prefix < old.count, prefix < new.count, old[prefix].text == new[prefix] { prefix += 1 }
    var suffix = 0
    while suffix < old.count - prefix, suffix < new.count - prefix,
      old[old.count - 1 - suffix].text == new[new.count - 1 - suffix]
    {
      suffix += 1
    }
    let was = old[prefix..<(old.count - suffix)]
    let now = new[prefix..<(new.count - suffix)]
    var middle: [Line] = []
    for (offset, line) in now.enumerated() {
      if offset < was.count {
        var kept = was[was.startIndex + offset]
        kept.text = line
        middle.append(kept)
      } else {
        middle.append(Line(id: nil, key: UUID().uuidString, text: line))
      }
    }
    let result = Array(old[..<prefix]) + middle + Array(old[(old.count - suffix)...])
    let before = prefix + middle.count - 1
    let anchor = before >= 0 ? result[before].key : ""
    for dropped in was.dropFirst(now.count) {
      anchored[anchor, default: []] += anchored.removeValue(forKey: dropped.key) ?? []
    }
    lines = result
    text = next
    write()
  }

  /// Returns once every keystroke typed so far is committed or has failed.
  func settle() async {
    await drain?.value
  }

  func retry() {
    write()
  }

  private func write() {
    if failure != nil { failure = nil }
    if since == nil { since = .now }
    guard drain == nil else { return }
    saving = true
    drain = Task { [weak self] in await self?.run() }
  }

  private func run() async {
    while let started = since {
      since = nil
      let writes = self.writes()
      let written = lines
      let showing = Set(written.compactMap(\.id))
      let removed = shown.subtracting(showing)
      let args: [String: ConvexEncodable?] = [
        "id": documentId,
        "blocks": JSON.array(writes),
        "base": JSON.array(baseOrder.map(JSON.string)),
        "removed": JSON.array(removed.sorted().map(JSON.string)),
      ]
      do {
        let created: [String: String] = try await client.mutation("documents:saveBody", with: args)
        for index in lines.indices where lines[index].id == nil {
          lines[index].id = created[lines[index].key]
        }
        let row = { (line: Line) in line.id ?? created[line.key] }
        baseOrder = order(written, written.map { row($0) ?? $0.key })
        for line in written { if let id = row(line) { baseText[id] = line.text } }
        shown = Set(written.compactMap(row))
        committed?(started)
      } catch {
        since = nil
        failure = describe(error)
      }
    }
    drain = nil
    saving = false
    answered()
  }

  /// The top-level order the writes spell, each line followed by the blocks kept beside it.
  private func order(_ written: [Line], _ keys: [String]) -> [String] {
    var ids = anchored[""] ?? []
    for (line, key) in zip(written, keys) {
      ids.append(key)
      ids += anchored[line.key] ?? []
    }
    return ids
  }

  /// The props BlockNote gives a new paragraph, so the web editor shows one written here as its own.
  private static let paragraph: [String: JSON] = [
    "backgroundColor": .string("default"), "textColor": .string("default"),
    "textAlignment": .string("left"),
  ]

  private func writes() -> [JSON] {
    var writes = (anchored[""] ?? []).compactMap(kept)
    for line in lines {
      writes.append(lineWrite(line))
      writes += (anchored[line.key] ?? []).compactMap(kept)
    }
    return writes
  }

  private func lineWrite(_ line: Line) -> JSON {
    guard let id = line.id else {
      return .object([
        "key": .string(line.key),
        "type": .string("paragraph"),
        "props": .object(Self.paragraph),
        "content": .object(["text": .string(line.text), "marks": .array([])]),
        "children": .array([]),
      ])
    }
    let row = rows[id]
    let base = baseText[id] ?? row?.content.text ?? ""
    let children = childIds(row)
    var write: [String: JSON] = [
      "id": .string(id),
      "key": .string(line.key),
      "base": .object([
        "content": .bool(line.text != base),
        "text": .string(base),
        "children": .array(children.map(JSON.string)),
      ]),
      "type": .string(row?.type ?? "paragraph"),
      "props": .object(row?.props ?? Self.paragraph),
      "content": .object([
        "text": .string(line.text),
        "marks": .array(shifted(row?.content ?? .init(text: "", marks: []), to: line.text)),
      ]),
      "children": .array(children.compactMap(kept)),
    ]
    if let table = row?.table { write["table"] = table }
    return .object(write)
  }

  /// A block the editor does not change, written as the row holds it.
  private func kept(_ id: String) -> JSON? {
    guard let row = rows[id] else { return nil }
    let children = childIds(row)
    var write: [String: JSON] = [
      "id": .string(id),
      "key": .string(id),
      "base": .object([
        "content": .bool(false),
        "text": .string(row.content.text),
        "children": .array(children.map(JSON.string)),
      ]),
      "type": .string(row.type),
      "props": .object(row.props),
      "content": .object(["text": .string(row.content.text), "marks": .array(row.content.marks)]),
      "children": .array(children.compactMap(kept)),
    ]
    if let table = row.table { write["table"] = table }
    return .object(write)
  }

  private func childIds(_ row: BlockRow?) -> [String] {
    (row?.children.blocks ?? []).filter { rows[$0] != nil }
  }

  /// The row's marks moved with the edit from its text to `next`, as the deployment moves them.
  private func shifted(_ rich: BlockRow.Rich, to next: String) -> [JSON] {
    let was = Array(rich.text.unicodeScalars)
    let now = Array(next.unicodeScalars)
    var prefix = 0
    while prefix < was.count, prefix < now.count, was[prefix] == now[prefix] { prefix += 1 }
    var suffix = 0
    while suffix + prefix < was.count, suffix + prefix < now.count,
      was[was.count - 1 - suffix] == now[now.count - 1 - suffix]
    {
      suffix += 1
    }
    let (from, to, inserted) = (prefix, was.count - suffix, now.count - prefix - suffix)
    let shift = inserted - (to - from)
    return rich.marks.compactMap { mark in
      guard case .object(var fields) = mark, let start = mark["from"]?.number,
        let end = mark["to"]?.number
      else { return nil }
      if Int(end) <= from { return mark }
      if Int(start) >= to {
        fields["from"] = .number(start + Double(shift))
        fields["to"] = .number(end + Double(shift))
        return .object(fields)
      }
      let last = max(from + inserted, Int(end) + shift)
      guard last > Int(start) else { return nil }
      fields["to"] = .number(Double(last))
      return .object(fields)
    }
  }

  private func answered() {
    read()
    changed?()
  }

  /// The rows as the editor shows them, taken once both reads answered and no keystroke waits.
  private func read() {
    guard let order = outline.value, blocks.status != .loadingFirstPage else { return }
    if blocks.status == .canLoadMore { return blocks.loadMore() }
    guard blocks.status == .exhausted, !saving, since == nil else { return }
    rows = Dictionary(uniqueKeysWithValues: blocks.results.map { ($0.id, $0) })
    var read: [Line] = []
    var anchors: [String: [String]] = [:]
    var hiding = 0
    var present: [String] = []
    for id in order {
      guard let row = rows[id] else { continue }
      present.append(id)
      hiding += descendants(row)
      if row.line {
        read.append(Line(id: id, key: id, text: row.content.text))
      } else {
        anchors[read.last?.key ?? "", default: []].append(id)
        hiding += 1
      }
    }
    baseOrder = present
    baseText = Dictionary(uniqueKeysWithValues: read.compactMap { line in line.id.map { ($0, line.text) } })
    shown = Set(read.compactMap(\.id))
    anchored = anchors
    if hidden != hiding { hidden = hiding }
    let same =
      read.count == lines.count && zip(read, lines).allSatisfy { $0.id == $1.id && $0.key == $1.key && $0.text == $1.text }
    if !same {
      lines = read
      text = read.map(\.text).joined(separator: "\n")
    }
    if !loaded { loaded = true }
  }

  private func descendants(_ row: BlockRow) -> Int {
    (row.children.blocks ?? []).reduce(0) { total, id in
      total + 1 + (rows[id].map(descendants) ?? 0)
    }
  }
}
