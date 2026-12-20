import ConvexEmbedded

/// The optimistic updates of a page's structural block writes, as `demos/notes/lib/laid.ts` lays
/// them for the TypeScript apps (docs/spec/mutations/optimistic.yaml, Plain): each lays its
/// mutation's rows over `pages:outline` and `pages:blocks` as the call is made, so the editor shows
/// the block and takes the caret before the device's run answers. Every write names its block by
/// the key it was made under; a new block's row stands under an id minted from its key until the
/// run lands the row. A row this device cannot open is left as it is.
@MainActor
enum Laid {
  typealias Update = @MainActor (OptimisticLocalStore) -> Void

  /// `blocks:insert`: a block of `text` under the block keyed `parent` after the one keyed `after`.
  static func inserted(
    space: String, page: String, parent: String?, after: String?, key: String, type: String,
    props: [String: JSON], text: String
  ) -> Update {
    { store in
      let above = parent.flatMap { row(store, page, $0) }
      let before = after.flatMap { row(store, page, $0) }
      guard row(store, page, key) == nil, (parent == nil || above != nil), (after == nil || before != nil)
      else { return }
      let under = above?["_id"]?.string
      let block = made(space: space, page: page, parent: under, key: key, type: type, props: props, text: text)
      rows(store, page) { held, last in last ? held + [block] : held }
      let place = before?["_id"]?.string
      orders(store, page) { within($0, space: space, page: page, parent: under, id: minted(key), after: place) }
    }
  }

  /// `blocks:split`: the block keyed `from` keeps its text before `at` of `base`, a block after it
  /// takes the rest.
  static func parted(
    page: String, from: String, at: Int, key: String, type: String, props: [String: JSON], base: String
  ) -> Update {
    { store in
      guard row(store, page, key) == nil, let source = row(store, page, from), let content = Rich(source["content"]),
        let id = source["_id"]?.string, let space = source["space"]?.string
      else { return }
      let (head, tail) = cut(content, at: at, base: base)
      let parent = source["parent"]?.string
      let block = made(space: space, page: page, parent: parent, key: key, type: type, props: props, text: tail.text)
      rows(store, page) { held, last in
        held.map { $0["_id"]?.string == id ? written($0, head) : $0 } + (last ? [block] : [])
      }
      orders(store, page) { within($0, space: space, page: page, parent: parent, id: minted(key), after: id) }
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
      rows(store, page) { held, _ in
        held.filter { $0["_id"]?.string != id }.map { $0["_id"]?.string == into ? written($0, content) : $0 }
      }
      orders(store, page) { held in
        let left = held.first { $0["parent"]?.string == id }.map(blocks) ?? []
        var rest = held.filter { $0["parent"]?.string != id }
        if !left.isEmpty, !rest.contains(where: { $0["parent"]?.string == into }) {
          rest.append(order(space: block["space"] ?? .null, page: page, parent: into, blocks: []))
        }
        return rest.map { order in
          var ids = blocks(order)
          if order["parent"]?.string == into {
            if let at = ids.firstIndex(of: id) { ids.replaceSubrange(at...at, with: left) } else { ids += left }
          } else if order["parent"]?.string == block["parent"]?.string {
            ids.removeAll { $0 == id }
          } else {
            return order
          }
          return replaced(order, "blocks", .array(ids.map(JSON.string)))
        }
      }
    }
  }

  /// `blocks:convert`: the block keyed `key` becomes `type` with `props`, `strip` leaving the start
  /// of its text.
  static func converted(page: String, key: String, type: String, props: [String: JSON], strip: String) -> Update {
    { store in
      guard let block = row(store, page, key), let current = Rich(block["content"]), let id = block["_id"]?.string
      else { return }
      let content = stripped(current, strip) ?? current
      rows(store, page) { held, _ in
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

  /// `page`'s block rows as each `pages:blocks` page holds them, edited by `edit` and laid again;
  /// `last` names the last page loaded, the one no other page continues from, which a new row joins.
  private static func rows(_ store: OptimisticLocalStore, _ page: String, _ edit: ([JSON], Bool) -> [JSON]) {
    let pages = store.getAllQueries("pages:blocks", yielding: JSON.self).filter {
      $0.args.decode("id", as: String.self) == page && $0.value?["page"] != nil
    }
    let cursors = Set(pages.compactMap { $0.args.decode("paginationOpts", as: JSON.self)?["cursor"]?.string })
    for query in pages {
      guard case .object(var value)? = query.value, case .array(let held)? = value["page"] else { continue }
      let last = value["continueCursor"]?.string.map { !cursors.contains($0) } ?? true
      value["page"] = .array(edit(held, last))
      store.setQuery("pages:blocks", args: query.args, to: JSON.object(value))
    }
  }

  /// The row keyed `key` among `page`'s held block rows.
  private static func row(_ store: OptimisticLocalStore, _ page: String, _ key: String) -> JSON? {
    for query in store.getAllQueries("pages:blocks", yielding: JSON.self)
    where query.args.decode("id", as: String.self) == page {
      guard case .array(let held)? = query.value?["page"] else { continue }
      if let found = held.first(where: { $0["key"]?.string == key }) { return found }
    }
    return nil
  }

  /// `page`'s orders, edited by `edit` and laid again, when the outline is held.
  private static func orders(_ store: OptimisticLocalStore, _ page: String, _ edit: ([JSON]) -> [JSON]) {
    guard let held = store.getQuery("pages:outline", with: ["id": page], yielding: [JSON].self) else { return }
    store.setQuery("pages:outline", with: ["id": page], to: edit(held))
  }

  /// `id` placed after `after` (first when nil) in the order of `parent`'s children.
  private static func within(
    _ held: [JSON], space: String, page: String, parent: String?, id: String, after: String?
  ) -> [JSON] {
    guard let at = held.firstIndex(where: { $0["parent"]?.string == parent }) else {
      return held + [order(space: .string(space), page: page, parent: parent, blocks: [id])]
    }
    var ids = blocks(held[at])
    let index = after.flatMap { ids.firstIndex(of: $0) }.map { $0 + 1 } ?? 0
    ids.insert(id, at: index)
    var laid = held
    laid[at] = replaced(held[at], "blocks", .array(ids.map(JSON.string)))
    return laid
  }

  private static func blocks(_ order: JSON) -> [String] {
    guard case .array(let ids)? = order["blocks"] else { return [] }
    return ids.compactMap(\.string)
  }

  private static func order(space: JSON, page: String, parent: String?, blocks: [String]) -> JSON {
    var fields: [String: JSON] = [
      "_id": .string(minted(parent ?? page)), "_creationTime": .number(0), "space": space, "page": .string(page),
      "blocks": .array(blocks.map(JSON.string)),
    ]
    if let parent { fields["parent"] = .string(parent) }
    return .object(fields)
  }

  /// A new block's row, as its insert writes it.
  private static func made(
    space: String, page: String, parent: String?, key: String, type: String, props: [String: JSON], text: String
  ) -> JSON {
    var fields: [String: JSON] = [
      "_id": .string(minted(key)), "_creationTime": .number(0), "space": .string(space), "page": .string(page),
      "key": .string(key), "type": .string(type), "props": .object(props), "seen": .object([:]),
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
