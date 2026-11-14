import OSLog
import notify
import Observation
import SwiftUI

/// What a launch argument asks the app to do by itself, through the same models a person's taps
/// drive, so a simulator run measures and shows the app without a hand on it:
/// `-drill measure` opens notes, types, searches and logs the latencies `Perf` saw;
/// `-drill edit` opens the second newest note and types into it; `-drill search:<words>` searches;
/// `-drill open:<n>` opens the n-th newest note; `-drill opens:<n>` opens each of the n newest notes
/// cold, held and after an animated back, logging each open's class and load average;
/// `-drill held:<n>` opens the n newest notes, logging the process's footprint as they are held,
/// then once the link drops opens each again offline; with `HELD_PAUSE` set it waits at 10 held
/// until the `dev.convex.embedded.notes.go` notification, so a memory graph taken at 10 and one
/// taken at the offline wait come from one process;
/// `-drill revisions` takes a savepoint and shows the revisions; `-drill offline` types once the
/// link drops.
@MainActor
enum Drill {
  static func run(_ app: AppModel) async {
    let arguments = ProcessInfo.processInfo.arguments
    guard let at = arguments.firstIndex(of: "-drill"), at + 1 < arguments.count else { return }
    let step = arguments[at + 1]
    await until { app.list.status != .loadingFirstPage }
    if step == "measure" {
      await measure(app)
    } else if step == "edit" {
      await until { app.connection.link == .online }
      await edit(app)
    } else if step == "revisions" {
      guard let first = app.list.results.first else { return }
      let note = app.open(first.id)
      await until { note.loaded }
      await note.savepoint()
      note.revisionsShown = true
    } else if step == "offline" {
      await offline(app)
    } else if step.hasPrefix("seed:") {
      await seed(app, Int(step.dropFirst("seed:".count)) ?? 14)
    } else if step.hasPrefix("big:") {
      let count = Int(step.dropFirst("big:".count)) ?? 200
      let held = app.list.results.first { $0.title == "Blocks \(count)" }
      let opened: NoteModel? = if let held { app.open(held.id) } else { await seed(app, count) }
      guard let note = opened else { return }
      await until { note.body.whole && note.body.tour != nil }
      note.body.tour?("measure")
    } else if step.hasPrefix("tour:") {
      guard let first = app.list.results.first else { return }
      let note = app.open(first.id)
      await until { note.body.whole && note.body.tour != nil }
      note.body.tour?(String(step.dropFirst("tour:".count)))
    } else if step.hasPrefix("held:") {
      await held(app, Int(step.dropFirst("held:".count)) ?? 40)
    } else if step.hasPrefix("opens:") {
      await opens(app, Int(step.dropFirst("opens:".count)) ?? 20)
    } else if step.hasPrefix("open:") {
      let index = Int(step.dropFirst("open:".count)) ?? 0
      guard app.list.results.indices.contains(index) else { return }
      app.open(app.list.results[index].id)
    } else if step.hasPrefix("search:") {
      app.search = String(step.dropFirst("search:".count))
    }
  }

  private static func measure(_ app: AppModel) async {
    while app.list.results.count < 64, app.list.status == .canLoadMore {
      app.list.loadMore()
      await until { app.list.status != .loadingMore }
    }
    for document in app.list.results.prefix(40) {
      let note = still { app.open(document.id) }
      await until { note.loaded || note.unavailable != nil }
      still { app.path = [] }
    }
    guard let first = app.list.results.first else { return }
    let note = still { app.open(first.id) }
    await until { note.loaded || note.unavailable != nil }
    for character in note.loaded ? " quick brown fox jumps over" : "" {
      note.type(note.title.draft + String(character))
      await note.title.settle()
      await until { app.list.results.first?.title == note.title.draft }
    }
    if note.loaded { await until { note.body.keyboard != nil } }
    for character in note.loaded ? "Typed on the device, one keystroke at a time." : "" {
      note.body.keyboard?(String(character))
      await note.body.settle()
    }
    still { app.path = [] }
    for words in ["roadmap", "budget", "meeting", "launch", "review", "notes", "plan", "draft"] {
      app.search = words
      await until { app.found.map { $0.status != .loadingFirstPage || $0.failure != nil } ?? false }
      app.search = ""
      await until { app.found == nil }
    }
    app.perf.report()
  }

  /// Opens each of the `count` newest notes: cold, again once it is off the stack and held
  /// (`held`), and once more right after an animated back (`animated`), logging each open's span,
  /// its class and the host's load average.
  private static func opens(_ app: AppModel, _ count: Int) async {
    if app.connection.link == .starting { await until { app.connection.link != .starting } }
    let link = app.connection.link == .online ? "online" : "offline"
    let ids = app.list.results.prefix(count).map(\.id)
    for id in ids {
      await sample(app, id, link, "cold")
      still { app.path = [] }
    }
    for id in ids {
      await sample(app, id, link, "held")
      still { app.path = [] }
    }
    for id in ids {
      await sample(app, id, link, "animated", animated: true)
      app.path = []
    }
    log.notice("opens done")
  }

  /// Opens each of the `count` newest notes and goes back, logging the process's footprint with
  /// none, 1, 10, 40 and 100 held; then, once the link drops, opens each again (`offline`).
  private static func held(_ app: AppModel, _ count: Int) async {
    await until { app.connection.link == .online }
    while app.list.results.count < count, app.list.status == .canLoadMore {
      app.list.loadMore()
      await until { app.list.status != .loadingMore }
    }
    let ids = app.list.results.prefix(count).map(\.id)
    footprint(0)
    for (index, id) in ids.enumerated() {
      await sample(app, id, "online", "cold")
      still { app.path = [] }
      if [1, 10, 40, 100].contains(index + 1) { footprint(index + 1) }
      if index + 1 == 10, ProcessInfo.processInfo.environment["HELD_PAUSE"] != nil {
        log.notice("held pause 10")
        await withCheckedContinuation { (resume: CheckedContinuation<Void, Never>) in
          var token: Int32 = 0
          notify_register_dispatch("dev.convex.embedded.notes.go", &token, .main) { token in
            notify_cancel(token)
            resume.resume()
          }
        }
      }
    }
    log.notice("held waiting offline")
    await until { app.connection.link == .offline }
    for id in ids {
      await sample(app, id, "offline", "offline")
      still { app.path = [] }
    }
    for id in ids {
      await shown(app, id)
      still { app.path = [] }
      await committed()
    }
    footprint(ids.count)
    log.notice("held done")
  }

  private static let log = Logger(subsystem: "dev.convex.embedded.notes", category: "perf")

  /// Opens `id` and logs its span, its class and the host's load average once its reads settle.
  @discardableResult
  private static func sample(
    _ app: AppModel, _ id: String, _ link: String, _ kind: String, animated: Bool = false
  ) async -> NoteModel {
    var load = [0.0, 0.0, 0.0]
    getloadavg(&load, 3)
    log.notice("opens begin \(id, privacy: .public) \(kind, privacy: .public)")
    let started = ContinuousClock.now
    let note = animated ? app.open(id) : still { app.open(id) }
    await until { note.loaded || note.unavailable != nil }
    let elapsed = started.duration(to: .now)
    let ms = Double(elapsed.components.seconds) * 1000 + Double(elapsed.components.attoseconds) / 1e15
    log.notice(
      "opens sample \(link, privacy: .public) \(kind, privacy: .public) \(id, privacy: .public) \(ms, format: .fixed(precision: 2), privacy: .public) ms load=\(load[0], format: .fixed(precision: 2), privacy: .public) \(note.unavailable ?? "loaded", privacy: .public)"
    )
    return note
  }

  private static func shown(_ app: AppModel, _ id: String) async {
    let started = ContinuousClock.now
    let note = still { app.open(id) }
    await withCheckedContinuation { (resume: CheckedContinuation<Void, Never>) in
      note.body.appeared = {
        note.body.appeared = nil
        resume.resume()
      }
    }
    let elapsed = started.duration(to: .now)
    let ms = Double(elapsed.components.seconds) * 1000 + Double(elapsed.components.attoseconds) / 1e15
    log.notice("held shown \(id, privacy: .public) \(ms, format: .fixed(precision: 2), privacy: .public) ms")
  }

  private static func committed() async {
    await withCheckedContinuation { (resume: CheckedContinuation<Void, Never>) in
      let observer = CFRunLoopObserverCreateWithHandler(nil, CFRunLoopActivity.beforeWaiting.rawValue, false, Int.max) {
        _, _ in resume.resume()
      }
      CFRunLoopAddObserver(CFRunLoopGetMain(), observer, .commonModes)
    }
  }

  /// Logs the process's physical footprint, the figure iOS kills an app on, and the bytes every
  /// malloc zone holds (the core's allocations among them), with `held` notes held.
  private static func footprint(_ held: Int) {
    var info = task_vm_info_data_t()
    var count = mach_msg_type_number_t(MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<integer_t>.size)
    let read = withUnsafeMutablePointer(to: &info) {
      $0.withMemoryRebound(to: integer_t.self, capacity: Int(count)) {
        task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), $0, &count)
      }
    }
    guard read == KERN_SUCCESS else { return }
    var heap = malloc_statistics_t()
    malloc_zone_statistics(nil, &heap)
    log.notice(
      "held footprint \(held) notes \(info.phys_footprint) B peak \(info.ledger_phys_footprint_peak) B malloc \(heap.size_in_use) B in \(heap.blocks_in_use) blocks"
    )
  }

  private static func edit(_ app: AppModel) async {
    guard app.list.results.count > 1 else { return }
    let note = app.open(app.list.results[1].id)
    await until { note.loaded }
    for character in " — edited on iPhone" {
      note.type(note.title.draft + String(character))
    }
    await until { note.body.keyboard != nil }
    note.body.keyboard?("\n")
    await note.body.settle()
    note.body.keyboard?("Written on the device: every keystroke commits to the local store first.")
    await note.settle()
  }

  /// Keeps the newest note open, and once the link drops, types into it offline; the writes sync
  /// when the link returns.
  private static func offline(_ app: AppModel) async {
    guard let first = app.list.results.first else { return }
    let note = app.open(first.id)
    await until { note.loaded }
    await until { app.connection.link == .offline }
    for character in " (offline edit)" {
      note.type(note.title.draft + String(character))
      await note.title.settle()
    }
    await until { note.body.keyboard != nil }
    note.body.keyboard?("\n")
    await note.body.settle()
    note.body.keyboard?("Written with the deployment down.")
    await note.settle()
  }

  /// Writes a note of `count` blocks through the block functions, a showcase of every kind first,
  /// then opens it.
  @discardableResult
  private static func seed(_ app: AppModel, _ count: Int) async -> NoteModel? {
    let client = app.client
    guard let document: Summary = try? await client.mutation("documents:write", with: ["title": "Blocks \(count)"])
    else { return nil }
    let base: [String: JSON] = Typeset.base
    let showcase: [(String, [String: JSON], String, Int, [(Int, Int, String, JSON)])] = [
      ("heading", base.merging(["level": .number(1)]) { $1 }, "Block editor", 0, []),
      ("paragraph", base, "Bold, italic, underline, strike, code and a link, as the web writes them.", 0, [
        (0, 4, "bold", .bool(true)), (6, 12, "italic", .bool(true)), (14, 23, "underline", .bool(true)),
        (25, 31, "strike", .bool(true)), (33, 37, "code", .bool(true)), (44, 48, "link", .string("https://convex.dev")),
      ]),
      ("heading", base.merging(["level": .number(2)]) { $1 }, "Lists", 0, []),
      ("bulletListItem", base, "A bullet", 0, []),
      ("bulletListItem", base, "Nested under it", 1, []),
      ("numberedListItem", base, "First", 0, []),
      ("numberedListItem", base, "Second", 0, []),
      ("checkListItem", base.merging(["checked": .bool(true)]) { $1 }, "Done already", 0, []),
      ("checkListItem", base.merging(["checked": .bool(false)]) { $1 }, "Still to do", 0, []),
      ("toggleListItem", base, "A toggle", 0, []),
      ("paragraph", base, "Hidden until the toggle opens", 1, []),
      ("heading", base.merging(["level": .number(3)]) { $1 }, "Other blocks", 0, []),
      ("quote", ["backgroundColor": .string("default"), "textColor": .string("default")], "A quote, set apart.", 0, []),
      ("codeBlock", ["language": .string("text")], "let answer = 42", 0, []),
      ("divider", [:], "", 0, []),
      ("callout", base, "A callout for what matters.", 0, []),
    ]
    var parents: [String?] = [nil]
    var last: [String: String] = [:]
    for index in 0..<count {
      let item =
        index < showcase.count
        ? showcase[index] : (["paragraph", "bulletListItem", "checkListItem"][index % 3], base, "Block \(index + 1) of \(count)", 0, [])
      let depth = min(item.3, parents.count - 1)
      let parent = parents[depth]
      let after = last[parent ?? ""]
      guard
        let made: String = try? await client.mutation(
          "blocks:insert",
          with: [
            "documentId": document.id, "parent": parent, "after": after, "type": item.0,
            "props": JSON.object(item.1), "text": item.2,
          ])
      else { return nil }
      if !item.4.isEmpty {
        let marks = item.4.reduce([Mark]()) { marks, mark in
          let (from, to, key, value) = mark
          return Edits.marked(
            marks, Edits.scalarAt(item.2, from), Edits.scalarAt(item.2, to), key, value)
        }
        try? await client.mutation(
          "blocks:edit", with: ["id": made, "content": Rich(text: item.2, marks: marks).json])
      }
      last[parent ?? ""] = made
      parents = Array(parents.prefix(depth + 1)) + [made]
    }
    return app.open(document.id)
  }

  /// Runs `change` without the navigation's animation, so the next step never lands mid-transition.
  @discardableResult
  private static func still<T>(_ change: () -> T) -> T {
    var transaction = Transaction()
    transaction.disablesAnimations = true
    return withTransaction(transaction, change)
  }

  /// Returns once `condition` holds, rechecked each time an observed value it read changes.
  private static func until(_ condition: @escaping @MainActor () -> Bool) async {
    final class Once: @unchecked Sendable {
      var resume: CheckedContinuation<Void, Never>?
      func fire() {
        resume?.resume()
        resume = nil
      }
    }
    while !condition() {
      let once = Once()
      await withCheckedContinuation { (resume: CheckedContinuation<Void, Never>) in
        once.resume = resume
        let held = withObservationTracking(condition) { DispatchQueue.main.async { once.fire() } }
        if held { once.fire() }
      }
    }
  }
}
