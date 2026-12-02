import ConvexMobile
import OSLog
import Observation
import SwiftUI

/// What launch arguments ask the app to do by itself, through the same models a person's taps
/// drive, so a simulator run shows and measures the app with no hand on it and no UI of its own:
/// `-name <name>` signs in as `name` when nobody is; `-drill seed` writes the fixed workspace the
/// screenshot set shows (arch/demo-workspace.md §8.10), once; `-drill open:<title>` opens the page
/// of that title; `-drill screen:<screen>` then shows `share`, `verify`, `devices`, `history`,
/// `comments`, `trash`, `settings`, `search:<words>` or `slash`; `-drill measure` types into the
/// first page's title and body and logs the latencies `Perf` saw. Several steps are joined by `,`.
@MainActor
enum Drill {
  private static let log = Logger(subsystem: "dev.convex.embedded.notes", category: "drill")

  static func run(_ app: AppModel) async {
    let arguments = ProcessInfo.processInfo.arguments
    if let at = arguments.firstIndex(of: "-name"), at + 1 < arguments.count, app.workspace == nil {
      await app.signIn(arguments[at + 1])
    }
    guard let at = arguments.firstIndex(of: "-drill"), at + 1 < arguments.count, let workspace = app.workspace
    else { return }
    for step in arguments[at + 1].split(separator: ",").map(String.init) {
      await run(step, app, workspace)
    }
  }

  private static func run(_ step: String, _ app: AppModel, _ workspace: Workspace) async {
    if step == "seed" {
      await seed(workspace)
    } else if step == "measure" {
      await measure(app, workspace)
    } else if step.hasPrefix("open:") {
      await open(String(step.dropFirst("open:".count)), workspace)
    } else if step.hasPrefix("screen:") {
      await screen(String(step.dropFirst("screen:".count)), workspace)
    }
    log.notice("drill \(step, privacy: .public) done")
  }

  /// The page titled `title` in any space, once its space's pages have loaded.
  private static func find(_ title: String, _ workspace: Workspace) async -> (SpaceModel, String)? {
    await loaded(workspace)
    for space in workspace.ordered {
      await until { space.pages.status != .loadingFirstPage || space.pages.failed != nil }
      if space.name == title, let home = space.home { return (space, home) }
      if let page = space.pages.results.first(where: { $0.name == title }) { return (space, page.id) }
    }
    return nil
  }

  private static func open(_ title: String, _ workspace: Workspace) async {
    guard let (space, id) = await find(title, workspace) else { return }
    let page = workspace.page(id, in: space)
    still { workspace.show(.page(id)) }
    await until { page.loaded || page.unavailable != nil }
  }

  private static func screen(_ name: String, _ workspace: Workspace) async {
    let shown: PageModel? = {
      guard case .page(let id)? = workspace.detail else { return nil }
      return workspace.page(id)
    }()
    switch name {
    case "share": if let shown { workspace.sheet = .share(shown.space.id) }
    case "history": shown?.history = true
    case "comments": shown?.discussing = true
    case "devices": workspace.show(.devices)
    case "trash": workspace.show(.trash)
    case "settings": workspace.show(.settings)
    case "add": workspace.sheet = .scan(.add)
    case "slash":
      guard let shown else { return }
      await until { shown.body.keyboard != nil && shown.body.focusStart != nil }
      shown.body.focusStart?()
      shown.body.keyboard?("/")
    default:
      if name.hasPrefix("search:") { workspace.sheet = .search(String(name.dropFirst("search:".count))) }
    }
  }

  /// The fixed workspace of the screenshot set: a shared space with a tree three deep, one page
  /// with every block kind and a savepoint, a trashed page, and a private space with one page.
  private static func seed(_ workspace: Workspace) async {
    await loaded(workspace)
    guard workspace.spaces.failed == nil, !workspace.ordered.contains(where: { $0.name == "Product" }) else { return }
    let client = workspace.client
    do {
      _ = await workspace.create(.shared, title: "Product")
      await until { workspace.ordered.contains { $0.name == "Product" } }
      guard let product = workspace.ordered.first(where: { $0.name == "Product" }) else { return }
      let roadmap = try await page(client, product, nil, "Roadmap", "🧭")
      let quarter = try await page(client, product, roadmap, "Q1 planning", "🎯")
      _ = try await page(client, product, quarter, "Launch checklist", "✅")
      let showcase = try await page(client, product, nil, "Block showcase", "📚")
      try await blocks(client, product, showcase)
      let _: Revision = try await client.mutation("rev:create", with: ["id": showcase])
      try await client.mutation("pages:tag", with: ["id": showcase, "tag": "design", "present": true])
      try await client.mutation("pages:tag", with: ["id": showcase, "tag": "editor", "present": true])
      let old = try await page(client, product, nil, "Old meeting notes", "📝")
      try await client.mutation("pages:trash", with: ["id": old])
      _ = await workspace.create(.private, title: "Journal")
      await until { workspace.ordered.contains { $0.kind == .private } }
      if let journal = workspace.ordered.first(where: { $0.kind == .private }) {
        let entry = try await page(client, journal, nil, "", "🌱", sealed: "Morning pages")
        _ = try await client.mutation(
          "blocks:insert",
          with: [
            "space": journal.id, "page": entry, "parent": nil, "after": nil, "type": "paragraph",
            "props": JSON.object([:]), "text": "",
            "sealed": JSON.object([
              "content": .object(["text": .string("Only my devices can read this."), "marks": .array([])]),
              "props": .object(Typeset.base),
            ]),
          ]) as String
      }
    } catch {
      log.error("seed failed: \(describe(error), privacy: .public)")
    }
  }

  private static func page(
    _ client: ConvexClient, _ space: SpaceModel, _ parent: String?, _ title: String, _ icon: String,
    sealed: String? = nil
  ) async throws -> String {
    var args: [String: ConvexEncodable?] = ["space": space.id, "parent": parent, "after": nil, "title": title, "icon": icon]
    if let sealed { args["sealed"] = sealed }
    return try await client.mutation("pages:create", with: args)
  }

  /// Every block kind, marks over a paragraph, a nested bullet and a toggle's child.
  private static func blocks(_ client: ConvexClient, _ space: SpaceModel, _ page: String) async throws {
    let base = Typeset.base
    let kinds: [(String, [String: JSON], String, Int, [(Int, Int, String, JSON)])] = [
      ("heading", base.merging(["level": .number(1)]) { $1 }, "Every block", 0, []),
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
    for item in kinds {
      let depth = min(item.3, parents.count - 1)
      let parent = parents[depth]
      let made: String = try await client.mutation(
        "blocks:insert",
        with: [
          "space": space.id, "page": page, "parent": parent, "after": last[parent ?? ""], "type": item.0,
          "props": JSON.object(item.1), "text": item.2,
        ])
      if !item.4.isEmpty {
        let marks = item.4.reduce([Mark]()) { marks, mark in
          let (from, to, key, value) = mark
          return Edits.marked(marks, Edits.scalarAt(item.2, from), Edits.scalarAt(item.2, to), key, value)
        }
        try await client.mutation("blocks:edit", with: ["id": made, "content": Rich(text: item.2, marks: marks).json])
      }
      last[parent ?? ""] = made
      parents = Array(parents.prefix(depth + 1)) + [made]
    }
  }

  /// Types into the first shared page's title and body, a keystroke at a time, and logs the spans.
  private static func measure(_ app: AppModel, _ workspace: Workspace) async {
    await loaded(workspace)
    guard let space = workspace.ordered.first(where: { $0.kind == .shared }) else { return }
    await until { space.pages.status != .loadingFirstPage || space.pages.failed != nil }
    guard let first = space.pages.results.first else { return }
    let page = workspace.page(first.id, in: space)
    still { workspace.show(.page(first.id)) }
    await until { page.loaded || page.unavailable != nil }
    guard page.loaded else { return }
    for character in " quick brown fox" {
      page.type(page.title.draft + String(character))
      await page.title.settle()
    }
    await until { page.body.keyboard != nil }
    for character in "Typed on the device, one keystroke at a time." {
      page.body.keyboard?(String(character))
      await page.body.settle()
    }
    app.perf.report()
  }

  private static func loaded(_ workspace: Workspace) async {
    await until { workspace.spaces.status != .loadingFirstPage || workspace.spaces.failed != nil }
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
