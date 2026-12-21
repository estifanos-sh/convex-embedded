import ConvexEmbedded

/// The optimistic updates of a page's structural block writes, as `demos/notes/lib/laid.ts` lays
/// them for the TypeScript apps (docs/spec/mutations/optimistic.yaml, Plain): each lays its
/// mutation's rows over the `pages:blocks` pages of the levels it changes as the call is made, so
/// the editor shows the block and takes the caret before the device's run answers. Every write
/// names its block by the key it was made under; a new block's row stands under an id minted from
/// its key, at its place in the held page of its level, until the run lands the row with the order
/// it chose. A row this device cannot open is left as it is.
@MainActor
enum Laid {
  typealias Update = @MainActor (OptimisticLocalStore) -> Void

  /// Where in a level a row is placed: first, after the row of an id, or last.
  private enum Place {
    case first
    case after(String)
    case end
  }

  /// `blocks:insert`: a block of `text` under the block keyed `parent` after the one keyed `after`.
  static func inserted(
    space: String, page: String, parent: String?, after: String?, key: String, type: String,
    props: [String: JSON], text: String
  ) -> Update {
    { store in
      let above = parent.flatMap { row(store, page, $0) }
      let before = after.flatMap { row(store, page, $0) }
      guard !holds(store, page, key), (parent == nil || above != nil), (after == nil || before != nil)
      else { return }
      let under = above?["_id"]?.string
      let block = made(space: space, page: page, parent: under, key: key, type: type, props: props, text: text)
      placed(store, page, under, before?["_id"]?.string.map(Place.after) ?? .first, [block])
      nest(store, page, under)
    }
  }

  /// `blocks:split`: the block keyed `from` keeps its text before `at` of `base`, a block after it
  /// takes the rest.
  static func parted(
    page: String, from: String, at: Int, key: String, type: String, props: [String: JSON], base: String
  ) -> Update {
    { store in
      guard !holds(store, page, key), let source = row(store, page, from), let content = Rich(source["content"]),
        let id = source["_id"]?.string, let space = source["space"]?.string
      else { return }
      let (head, tail) = cut(content, at: at, base: base)
      let parent = source["parent"]?.string
      let block = made(space: space, page: page, parent: parent, key: key, type: type, props: props, text: tail.text)
      rows(store, page, [id]) { held in held.map { $0["_id"]?.string == id ? written($0, head) : $0 } }
      placed(store, page, parent, .after(id), [block])
    }
  }

  /// `blocks:merge`: `from`'s text joins the end of `to`'s, its children follow `to`'s (in its
  /// place when it was one of them), and it leaves the page.
  static func merged(page: String, from: String, to: String) -> Update {
    { store in
      guard let block = row(store, page, from), let target = row(store, page, to),
        let taken = Rich(block["content"]), let kept = Rich(target["content"]),
        let id = block["_id"]?.string, let into = target["_id"]?.string
      else { return }
      let content = joined(kept, taken)
      let left = pages(store, page).filter { $0.args.decode("parent", as: String.self) == id }.flatMap {
        query -> [JSON] in
        guard case .array(let held)? = value(store, query)?["page"] else { return [] }
        return held
      }.sorted { ($0["order"]?.string ?? "") < ($1["order"]?.string ?? "") }
      let gone = Set(left.compactMap { $0["_id"]?.string })
      if !left.isEmpty {
        let place = block["parent"]?.string == into ? Place.after(id) : .end
        placed(store, page, into, place, left.map { replaced($0, "parent", .string(into)) })
      }
      rows(store, page, gone.union([id, into])) { held in
        held.filter { row in
          row["_id"]?.string != id && !(row["parent"]?.string == id && gone.contains(row["_id"]?.string ?? ""))
        }.map { $0["_id"]?.string == into ? written($0, content) : $0 }
      }
      if !left.isEmpty { nest(store, page, into) }
    }
  }

  /// `blocks:convert`: the block keyed `key` becomes `type` with `props`, `strip` leaving the start
  /// of its text.
  static func converted(page: String, key: String, type: String, props: [String: JSON], strip: String) -> Update {
    { store in
      guard let block = row(store, page, key), let current = Rich(block["content"]), let id = block["_id"]?.string
      else { return }
      let content = stripped(current, strip) ?? current
      rows(store, page, [id]) { held in
        held.map { row in
          guard row["_id"]?.string == id else { return row }
          return replaced(replaced(written(row, content), "type", .string(type)), "props", .object(props))
        }
      }
    }
  }

  /// The id a new row's optimistic copy stands under until its run lands it: never sent anywhere.
  private static func minted(_ key: String) -> String {
    "optimistic:" + key
  }

  /// A held `pages:blocks` page of the page's blocks, as its subscription decoded it: the store
  /// keeps that decode, so finding a row in it decodes nothing again.
  private typealias Held = OptimisticQuery<PageResult<BlockRow>>

  /// `page`'s held block pages, of every level.
  private static func pages(_ store: OptimisticLocalStore, _ page: String) -> [Held] {
    store.getAllQueries("pages:blocks", yielding: PageResult<BlockRow>.self).filter {
      $0.args.decode("id", as: String.self) == page
    }
  }

  /// One held page as JSON, which a write that edits it lays again: only the pages a write edits are
  /// decoded so, never every page the device holds.
  private static func value(_ store: OptimisticLocalStore, _ query: Held) -> [String: JSON]? {
    let args: [String: ConvexEncodable?] = [
      "id": query.args.decode("id", as: JSON.self) ?? .null,
      "parent": query.args.decode("parent", as: JSON.self) ?? .null,
      "paginationOpts": query.args.decode("paginationOpts", as: JSON.self) ?? .null,
    ]
    guard case .object(let value)? = store.getQuery("pages:blocks", with: args, yielding: JSON.self) else { return nil }
    return value
  }

  /// `page`'s held pages that hold a row of an id in `ids`, edited by `edit` and laid again.
  private static func rows(
    _ store: OptimisticLocalStore, _ page: String, _ ids: Set<String>, _ edit: ([JSON]) -> [JSON]
  ) {
    for query in pages(store, page) where query.value?.page.contains(where: { ids.contains($0._id) }) == true {
      guard var value = value(store, query), case .array(let held)? = value["page"] else { continue }
      value["page"] = .array(edit(held))
      store.setQuery("pages:blocks", args: query.args, to: JSON.object(value))
    }
  }

  /// Whether `page`'s held block rows hold the one keyed `key`.
  private static func holds(_ store: OptimisticLocalStore, _ page: String, _ key: String) -> Bool {
    pages(store, page).contains { $0.value?.page.contains { $0.key == key } == true }
  }

  /// The row keyed `key` among `page`'s held block rows.
  private static func row(_ store: OptimisticLocalStore, _ page: String, _ key: String) -> JSON? {
    for query in pages(store, page) where query.value?.page.contains(where: { $0.key == key }) == true {
      guard case .array(let held)? = value(store, query)?["page"] else { continue }
      if let found = held.first(where: { $0["key"]?.string == key }) { return found }
    }
    return nil
  }

  /// `made` placed at `place` in the level beneath `parent` (the top level when nil), in whichever
  /// held page of the level holds that place. Each takes the order of the row before it there: the
  /// run's row, with the order it chose, replaces the copy, and nothing on this device sorts by it.
  private static func placed(
    _ store: OptimisticLocalStore, _ page: String, _ parent: String?, _ place: Place, _ made: [JSON]
  ) {
    for query in pages(store, page) where query.args.decode("parent", as: String.self) == parent {
      guard let typed = query.value else { continue }
      let at: Int? =
        switch place {
        case .first: query.args.decode("paginationOpts", as: JSON.self)?["cursor"] == .null ? 0 : nil
        case .after(let id): typed.page.firstIndex { $0._id == id }.map { $0 + 1 }
        case .end: typed.isDone ? typed.page.count : nil
        }
      guard let at, var value = value(store, query), case .array(let held)? = value["page"], at <= held.count
      else { continue }
      let order = held[..<at].last?["order"] ?? held[at...].first?["order"] ?? .string("")
      var laid = held
      laid.insert(contentsOf: made.map { replaced($0, "order", order) }, at: at)
      value["page"] = .array(laid)
      store.setQuery("pages:blocks", args: query.args, to: JSON.object(value))
      return
    }
  }

  /// The block of `id` has a block beneath it, as the write that gives it one sets.
  private static func nest(_ store: OptimisticLocalStore, _ page: String, _ id: String?) {
    guard let id else { return }
    rows(store, page, [id]) { held in
      held.map { $0["_id"]?.string == id && $0["nested"] != .bool(true) ? replaced($0, "nested", .bool(true)) : $0 }
    }
  }

  /// A new block's row, as its insert writes it.
  private static func made(
    space: String, page: String, parent: String?, key: String, type: String, props: [String: JSON], text: String
  ) -> JSON {
    var fields: [String: JSON] = [
      "_id": .string(minted(key)), "_creationTime": .number(0), "space": .string(space), "page": .string(page),
      "order": .string(""), "key": .string(key), "type": .string(type), "props": .object(props), "seen": .object([:]),
    ]
    if let parent { fields["parent"] = .string(parent) }
    return written(.object(fields), Rich(text: text, marks: []))
  }

  private static func written(_ row: JSON, _ content: Rich) -> JSON {
    replaced(replaced(row, "content", content.json), "text", .string(content.text))
  }

  private static func replaced(_ row: JSON, _ field: String, _ value: JSON) -> JSON {
    guard case .object(var fields) = row else { return row }
    fields[field] = value
    return .object(fields)
  }

  /// Enter at the UTF-16 offset `at` of `base`, the text the editor showed, as `cut` in
  /// `demos/notes/convex/lib/blocks.ts` splits it.
  private static func cut(_ content: Rich, at: Int, base: String) -> (head: Rich, tail: Rich) {
    let all = Array(content.text.unicodeScalars)
    let point = scalar(content.text, mapped(Array(content.text.utf16), Array(base.utf16), at))
    return (
      Rich(text: String(String.UnicodeScalarView(all[..<point])), marks: clipped(content.marks, 0, point)),
      Rich(text: String(String.UnicodeScalarView(all[point...])), marks: clipped(content.marks, point, all.count))
    )
  }

  /// `block`'s text and marks after `target`'s, as `joined` in `demos/notes/convex/lib/blocks.ts`.
  private static func joined(_ target: Rich, _ block: Rich) -> Rich {
    let offset = target.text.unicodeScalars.count
    return Rich(
      text: target.text + block.text,
      marks: target.marks
        + block.marks.map { Mark(from: $0.from + offset, to: $0.to + offset, key: $0.key, value: $0.value) })
  }

  /// `strip` gone from the start of the text, as `stripped` in `demos/notes/convex/lib/blocks.ts`.
  private static func stripped(_ content: Rich, _ strip: String) -> Rich? {
    guard !strip.isEmpty, content.text.hasPrefix(strip) else { return nil }
    let cut = strip.unicodeScalars.count
    return Rich(
      text: String(String.UnicodeScalarView(content.text.unicodeScalars.dropFirst(cut))),
      marks: shifted(content.marks, 0, cut, 0))
  }

  /// `demos/notes/lib/rich.ts`, `mapped`.
  private static func mapped(_ current: [UInt16], _ base: [UInt16], _ at: Int) -> Int {
    guard base != current else { return at }
    var prefix = 0
    while prefix < base.count, prefix < current.count, base[prefix] == current[prefix] { prefix += 1 }
    var suffix = 0
    while suffix + prefix < base.count, suffix + prefix < current.count,
      base[base.count - suffix - 1] == current[current.count - suffix - 1]
    {
      suffix += 1
    }
    if at <= prefix { return at }
    if at >= base.count - suffix { return at + current.count - base.count }
    return current.count - suffix
  }

  /// `demos/notes/lib/rich.ts`, `scalarAt`.
  private static func scalar(_ text: String, _ at: Int) -> Int {
    var units = 0
    for (index, scalar) in text.unicodeScalars.enumerated() {
      units += scalar.utf16.count
      if units > at { return index }
    }
    return text.unicodeScalars.count
  }

  /// `demos/notes/lib/rich.ts`, `clipped`.
  private static func clipped(_ marks: [Mark], _ from: Int, _ to: Int) -> [Mark] {
    marks.compactMap { mark in
      let start = max(mark.from, from)
      let end = min(mark.to, to)
      return end > start ? Mark(from: start - from, to: end - from, key: mark.key, value: mark.value) : nil
    }
  }

  /// `demos/notes/lib/rich.ts`, `shifted`.
  private static func shifted(_ marks: [Mark], _ from: Int, _ to: Int, _ inserted: Int) -> [Mark] {
    let shift = inserted - (to - from)
    return marks.compactMap { mark in
      if mark.to <= from { return mark }
      if mark.from >= to { return Mark(from: mark.from + shift, to: mark.to + shift, key: mark.key, value: mark.value) }
      let end = max(from + inserted, mark.to + shift)
      return end > mark.from ? Mark(from: mark.from, to: end, key: mark.key, value: mark.value) : nil
    }
  }
}

extension Rich {
  /// A row's plain rich text; nil for an envelope this device cannot open
  /// (docs/spec/fields/sealed.yaml, Delivered).
  init?(_ json: JSON?) {
    guard let text = json?["text"]?.string, case .array(let held)? = json?["marks"] else { return nil }
    var marks: [Mark] = []
    for item in held {
      guard let from = item["from"]?.number, let to = item["to"]?.number, let key = item["key"]?.string else {
        return nil
      }
      marks.append(Mark(from: Int(from), to: Int(to), key: key, value: item["value"] ?? .null))
    }
    self.init(text: text, marks: marks)
  }
}
