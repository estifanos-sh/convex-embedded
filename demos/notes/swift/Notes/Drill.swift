// The drills build only into the Bench configuration (`DRILL`): a shipped app carries none of this.
#if DRILL
import Combine
import ConvexEmbedded
import OSLog
import Observation
import SwiftUI

/// What launch arguments ask the app to do by itself, through the same models a person's taps
/// drive, so a simulator run shows and measures the app with no hand on it and no UI of its own:
/// `-name <name>` creates the account `name` when nobody is signed in; `-drill seed` writes this device's part of the
/// screenshot workspace once `convex run seed:run` wrote the rest: a private space, sealed here, and
/// the favorites; `-drill open:<title>` opens the page
/// of that title; `-drill space:<name>` shows that space's pages; `-drill screen:<screen>` then
/// shows `home`, `new`, `share`, `devices`, `history`, `comments`, `icon`, `tags`, `trash`, `settings`, `add`,
/// `approve:<request>`, `search:<words>` or `slash`; `-drill made:<kind>|<name>` makes a space of that kind and name, and
/// `-drill page:<space>|<title>|<text>` a page in it with one block, typed whole, and holds the page's reads for the app's life; `-drill measure` types into the
/// first page's title and body and logs the latencies `Perf` saw; `-drill write:<title>|<text>` makes a
/// page of that title in the first shared space and types its text into a block a keystroke at a
/// time, `-drill type:<title>|<text>` types on at the end of that page's last block through the editor,
/// `-drill burst:<title>|<text>` types it there with no wait for any write, `-drill retitle:<title>|<text>`
/// types it so at the end of that page's title and logs `drill retitle behind <n> draft <title>`,
/// the reads that moved the draft as it typed and the draft once every write settled, `-drill blank:<title>`
/// makes an empty page, `-drill enter:<title>|<text>` presses Enter at the end of that page's title and
/// types on, in the one field that holds the title and the line under it,
/// `-drill lead:<title>|<offset>|<keys>` types into that field at a UTF-16 offset (`⏎` Enter, `⌫`
/// backspace), `-drill kill` ends the process at once, as the system kills it, and `-drill dump` logs each shared
/// page's title and block texts in order, and a block's `text` where it differs from its content,
/// `-drill peers` logs the session's links and each room member's turns and carrier, `-drill request`
/// logs the text a locked device asks one of its account's devices to scan, and `-drill unlock:<text>`
/// gives a text to `keys.unlock`, as a scan of it does;
/// `-drill join:<text>` opens an invite link's text as the link `<site>/join#<text>` does;
/// `-drill invite:<space>` logs `drill invite <text>`, the text of an editor's link to that space,
/// and `-drill accept:<text>` opens such a text and joins, logging `drill accept ok`;
/// `-drill unlocked` waits until this device's keys are unlocked, `-drill linked` until the session links another device and the logs seat this one in a room, `-drill roomed` until a room seats another user, `-drill offline` until the socket
/// to the deployment is lost, `-drill idle` until it is open with no write unsettled; `-drill exchange:<mine>|<theirs>|<n>|<ms>`
/// shows the page `theirs`, appends `n` letters to the first block of the page `mine`, one write each
/// `ms` apart, logging `drill wrote <i>` as each is called, logs `drill saw <length>` each time the first block of
/// `theirs` grows, and ends once it has seen `n` (`packages/embedded/bench/p2p.ts` reads both).
/// Several steps are joined by `,`.
@MainActor
final class Drill {
  private let log = Logger(subsystem: "dev.convex.embedded.notes", category: "drill")
  let rendered = Rendered()

  func run(_ app: AppModel) async {
    let arguments = ProcessInfo.processInfo.arguments
    if let at = arguments.firstIndex(of: "-name"), at + 1 < arguments.count, app.workspace == nil {
      await app.create(arguments[at + 1])
      if let failure = app.signInFailure { log.error("drill signin \(failure, privacy: .public)") }
    }
    guard let at = arguments.firstIndex(of: "-drill"), at + 1 < arguments.count, let workspace = app.workspace
    else { return }
    for step in arguments[at + 1].split(separator: ",").map(String.init) {
      await run(step, app, workspace)
    }
  }

  private func run(_ step: String, _ app: AppModel, _ workspace: Workspace) async {
    if step == "seed" {
      await seed(workspace)
    } else if step == "measure" {
      await measure(app, workspace)
    } else if step == "dump" {
      await dump(workspace)
    } else if step == "peers" {
      await peers(app, workspace)
    } else if step == "linked" {
      await until { if case .open(let links, _) = app.session { links > 0 } else { false } }
      // docs/spec/sync/peers.yaml, Keyrings
      for await report in workspace.client.watchPeers().values where !report.isEmpty { break }
    } else if step == "roomed" {
      // docs/spec/sync/peers.yaml, Scope, Homes
      await until { if case .open = app.session { true } else { false } }
      for await report in workspace.client.watchPeers().values
      where report.contains(where: { !$0.members.isEmpty }) { break }
    } else if step == "unlocked" {
      await until { workspace.keys.value?.kind == .unlocked }
    } else if step == "offline" {
      await until { app.connection.link == .offline }
    } else if step == "online" {
      await until { app.connection.link == .online }
    } else if step == "idle" {
      await until { app.connection.link == .online && app.connection.stance.unsent == 0 }
    } else if step.hasPrefix("exchange:") {
      await exchange(String(step.dropFirst("exchange:".count)), workspace)
    } else if step == "request" {
      await until { workspace.keys.value?.request != nil || workspace.keys.value?.kind == .unlocked }
      log.notice("drill request \(workspace.keys.value?.request ?? "none", privacy: .public)")
    } else if step.hasPrefix("unlock:") {
      let failure = await workspace.unlock(String(step.dropFirst("unlock:".count)))
      log.notice("drill unlock \(failure ?? "ok", privacy: .public)")
    } else if step.hasPrefix("write:") {
      await write(String(step.dropFirst("write:".count)), workspace)
    } else if step.hasPrefix("type:") {
      await type(String(step.dropFirst("type:".count)), workspace)
    } else if step.hasPrefix("refile:") {
      await refile(String(step.dropFirst("refile:".count)), workspace)
    } else if step.hasPrefix("burst:") {
      await burst(String(step.dropFirst("burst:".count)), workspace)
    } else if step.hasPrefix("retitle:") {
      await retitle(String(step.dropFirst("retitle:".count)), workspace)
    } else if step.hasPrefix("enter:") {
      await enter(String(step.dropFirst("enter:".count)), workspace)
    } else if step.hasPrefix("lead:") {
      await lead(String(step.dropFirst("lead:".count)), workspace)
    } else if step == "kill" {
      log.notice("drill kill")
      Darwin.kill(getpid(), SIGKILL)
    } else if step.hasPrefix("blank:") {
      await blank(String(step.dropFirst("blank:".count)), workspace)
    } else if step.hasPrefix("space:") {
      let name = String(step.dropFirst("space:".count))
      await loaded(workspace)
      await until { workspace.ordered.contains { $0.name == name } }
      if let space = workspace.ordered.first(where: { $0.name == name }) { still { workspace.show(.space(space.id)) } }
    } else if step.hasPrefix("made:") {
      await made(String(step.dropFirst("made:".count)), workspace)
    } else if step.hasPrefix("page:") {
      await page(String(step.dropFirst("page:".count)), workspace)
    } else if step.hasPrefix("open:") {
      await open(String(step.dropFirst("open:".count)), workspace)
    } else if step.hasPrefix("join:") {
      app.invitation = Invitation(text: String(step.dropFirst("join:".count)))
    } else if step.hasPrefix("invite:") {
      await invite(String(step.dropFirst("invite:".count)), app, workspace)
    } else if step.hasPrefix("accept:") {
      await accept(String(step.dropFirst("accept:".count)), workspace)
    } else if step.hasPrefix("screen:") {
      await screen(String(step.dropFirst("screen:".count)), workspace)
    } else if step.hasPrefix("scale.") {
      await scale(String(step.dropFirst("scale.".count)), app, workspace)
    }
    log.notice("drill \(step, privacy: .public) done")
  }

  /// The page titled `title` in any space, once its space's pages have loaded.
  private func find(_ title: String, _ workspace: Workspace) async -> (SpaceModel, PageID)? {
    await loaded(workspace)
    for space in workspace.ordered {
      await until { space.pages.status != .loadingFirstPage || space.pages.failed != nil }
      if let page = space.pages.results.first(where: { $0.name == title }) { return (space, page.id) }
    }
    return nil
  }

  private func open(_ title: String, _ workspace: Workspace) async {
    guard let (space, id) = await find(title, workspace) else { return }
    let page = workspace.page(id, in: space)
    still { workspace.show(.page(id, space.id)) }
    await until { page.loaded || page.unavailable != nil }
  }

  private func screen(_ name: String, _ workspace: Workspace) async {
    let shown: PageModel? = {
      guard case .page(let id, let space)? = workspace.detail else { return nil }
      return workspace.page(id, in: space)
    }()
    switch name {
    case "share": if let shown { workspace.sheet = .share(shown.space.id) }
    case "history": shown?.history = true
    case "comments": shown?.sheet = .comments
    case "icon": shown?.sheet = .icon
    case "tags": shown?.sheet = .tags
    case "devices": workspace.show(.devices)
    case "trash": workspace.show(.trash)
    case "settings": workspace.show(.settings)
    case "add": workspace.sheet = .scan(.add)
    case "home": still { workspace.path = [] }
    case "new": workspace.sheet = .newSpace
    case "slash":
      guard let shown else { return }
      await until { shown.body.editor != nil }
      shown.body.editor?.keyboard("/")
    default:
      if name.hasPrefix("search:") { workspace.sheet = .search(String(name.dropFirst("search:".count))) }
      if name.hasPrefix("approve:") { workspace.sheet = .approve(String(name.dropFirst("approve:".count))) }
    }
  }

  /// The device's part of the screenshot workspace, after `convex run seed:run` wrote the shared
  /// spaces (`demos/notes/convex/samples.ts`): a private "Journal" whose title, page and block this
  /// device seals, which the deployment cannot, and this device's favorites.
  private func seed(_ workspace: Workspace) async {
    await loaded(workspace)
    guard workspace.spaces.failed == nil, !workspace.ordered.contains(where: { $0.kind == .private }) else { return }
    let client = workspace.client
    do {
      _ = await workspace.create(.private, title: "Journal")
      await until { workspace.ordered.contains { $0.kind == .private } }
      if let journal = workspace.ordered.first(where: { $0.kind == .private }) {
        let entry: PageID = try await client.mutation(
          "pages:create",
          with: ["space": journal.id, "parent": nil, "after": nil, "title": "Morning pages", "icon": "🌱"])
        _ = try await client.mutation(
          "blocks:insert",
          with: [
            "space": journal.id, "page": entry, "parent": nil, "after": nil,
            "key": UUID().uuidString.lowercased(), "type": "paragraph",
            "props": JSON.object(Typeset.base), "text": "Only my devices can read this.",
          ]) as String
      }
      for title in ["Launch plan", "Roadmap"] {
        guard let (_, id) = await find(title, workspace) else { continue }
        let _: Bool = try await client.mutation("local/pins:toggle", with: ["page": id])
      }
    } catch {
      log.error("seed failed: \(describe(error), privacy: .public)")
    }
  }

  /// Types into the first shared page's title and body, a keystroke at a time, and logs the spans.
  private func measure(_ app: AppModel, _ workspace: Workspace) async {
    await loaded(workspace)
    guard let space = workspace.ordered.first(where: { $0.kind == .shared }) else { return }
    await until { space.pages.status != .loadingFirstPage || space.pages.failed != nil }
    guard let first = space.pages.results.first else { return }
    let page = workspace.page(first.id, in: space)
    still { workspace.show(.page(first.id, space.id)) }
    await until { page.loaded || page.unavailable != nil }
    guard page.loaded else { return }
    for character in " quick brown fox" {
      page.type(page.title.draft + String(character))
      await page.title.settle()
    }
    await until { page.body.editor != nil }
    for character in "Typed on the device, one keystroke at a time." {
      page.body.editor?.keyboard(String(character))
      await page.body.settle()
    }
    app.perf.report()
  }

  private func write(_ spec: String, _ workspace: Workspace) async {
    let parts = spec.split(separator: "|", maxSplits: 1).map(String.init)
    guard parts.count == 2 else { return }
    await loaded(workspace)
    guard let space = workspace.ordered.first(where: { $0.kind == .shared }) else { return }
    let client = workspace.client
    do {
      let page: PageID = try await client.mutation(
        "pages:create", with: ["space": space.id, "parent": nil, "after": nil, "title": parts[0]])
      let block = UUID().uuidString.lowercased()
      let _: String = try await client.mutation(
        "blocks:insert",
        with: [
          "space": space.id, "page": page, "parent": nil, "after": nil, "key": block, "type": "paragraph",
          "props": JSON.object([:]), "text": "",
        ])
      var shown = ""
      for character in parts[1] {
        let next = shown + String(character)
        try await client.mutation("blocks:type", with: ["space": space.id, "block": block, "text": next, "base": shown])
        shown = next
      }
    } catch {
      log.error("write failed: \(describe(error), privacy: .public)")
    }
    await open(parts[0], workspace)
  }

  private func type(_ spec: String, _ workspace: Workspace) async {
    let parts = spec.split(separator: "|", maxSplits: 1).map(String.init)
    guard parts.count == 2 else { return log.notice("drill type refused: the step names no page and text") }
    guard let (space, id) = await find(parts[0], workspace) else {
      return log.notice("drill type refused: no page titled \(parts[0], privacy: .public)")
    }
    let page = workspace.page(id, in: space)
    still { workspace.show(.page(id, space.id)) }
    await until { page.loaded || page.unavailable != nil }
    if let failure = page.unavailable {
      return log.notice("drill type refused: the page is unavailable, \(String(describing: failure), privacy: .public)")
    }
    await until { page.body.loaded && page.body.editor != nil }
    guard page.body.rows.values.contains(where: { EditorController.shape($0) == .text }) else {
      return log.notice("drill type refused: the page holds no text block")
    }
    for character in parts[1] {
      page.body.editor?.keyboard(String(character))
      await page.body.settle()
    }
    log.notice("drill type typed \(parts[1].count, privacy: .public)")
  }

  /// Types `text` at the end of the page's last block as fast as keys arrive: each key on its own
  /// turn of the main queue, so the answers of the writes before it can land between keys, and
  /// nothing waits for a write.
  private func burst(_ spec: String, _ workspace: Workspace) async {
    let parts = spec.split(separator: "|", maxSplits: 1).map(String.init)
    guard parts.count == 2, let (space, id) = await find(parts[0], workspace) else { return }
    let page = workspace.page(id, in: space)
    still { workspace.show(.page(id, space.id)) }
    await until { page.loaded || page.unavailable != nil }
    await until { page.body.loaded && page.body.editor != nil }
    for character in parts[1] {
      page.body.editor?.keyboard(String(character))
      await turn()
    }
    log.notice("drill burst typed \(parts[1].count, privacy: .public)")
  }

  /// Types `text` at the end of the title of the page titled `title`, each key at the end of 30 ms of
  /// work on the main queue, as a field's keystroke lands behind a render: the answers to the keys
  /// before it queue on main meanwhile, ahead of its call. A read that moves the draft as it types was
  /// handed before a key's write was made (docs/spec/queries/watches.yaml, Taken).
  private func retitle(_ spec: String, _ workspace: Workspace) async {
    let parts = spec.split(separator: "|", maxSplits: 1).map(String.init)
    guard parts.count == 2, let (space, id) = await find(parts[0], workspace) else { return }
    let page = workspace.page(id, in: space)
    still { workspace.show(.page(id, space.id)) }
    await until { page.loaded || page.unavailable != nil }
    await until { page.body.loaded && page.body.editor != nil }
    let before = page.title.moves
    for character in parts[1] {
      // Held on main, never yielded: the answers to the keys before must queue behind this one.
      let busy = ContinuousClock.now + .milliseconds(30)
      while ContinuousClock.now < busy {}
      page.type(page.title.draft + String(character))
      await turn()
    }
    await page.title.settle()
    let behind = page.title.moves - before
    log.notice("drill retitle behind \(behind, privacy: .public) draft \(page.title.draft, privacy: .public)")
  }

  /// Writes a page in the space named `name` as Write does and types `text` into its first line, a
  /// key a turn, while that line's insert settles; then another write sets the block's text color,
  /// and one more key is typed. The key's run computes over the block as it then stands, so the
  /// color stays (logged as `drill refile color`).
  private func refile(_ spec: String, _ workspace: Workspace) async {
    let parts = spec.split(separator: "|", maxSplits: 1).map(String.init)
    guard parts.count == 2 else { return }
    await loaded(workspace)
    await until { workspace.ordered.contains { $0.name == parts[0] } }
    guard let space = workspace.ordered.first(where: { $0.name == parts[0] }) else { return }
    still { workspace.show(.space(space.id)) }
    await workspace.create(in: space, under: nil)
    guard case .page(let id, _)? = workspace.detail else {
      return log.notice("drill refile refused: Write opened no page")
    }
    let page = workspace.page(id, in: space)
    await until { page.body.loaded && page.body.editor != nil }
    page.body.editor?.lead.type("\n", at: nil)
    for character in parts[1] {
      page.body.editor?.lead.type(String(character), at: nil)
      await turn()
    }
    await page.settle()
    let client = workspace.client
    let all: [String: ConvexEncodable?] = ["numItems": 8.0, "cursor": nil]
    guard case .array(let rows)? = await answer(client, "pages:blocks", ["id": id, "paginationOpts": all])?["page"],
      case .string(let key)? = rows.first?["key"], case .object(var props)? = rows.first?["props"]
    else { return log.notice("drill refile refused: the page holds no block") }
    props["textColor"] = .string("red")
    do {
      try await client.mutation("blocks:set", with: ["block": key, "type": "paragraph", "props": JSON.object(props)])
    } catch {
      return log.error("drill refile write failed: \(describe(error), privacy: .public)")
    }
    await until { page.body.rows[key]?.props["textColor"] == .string("red") }
    page.body.editor?.lead.type("!", at: nil)
    await page.settle()
    let after = await answer(client, "pages:blocks", ["id": id, "paginationOpts": all])?["page"]
    guard case .array(let read)? = after, let row = read.first else { return }
    log.notice(
      """
      drill refile color \(row["props"]?["textColor"]?.shown ?? "none", privacy: .public) \
      text \(row["content"]?["text"]?.shown ?? "none", privacy: .public)
      """)
  }

  /// Presses Enter at the end of the title of the page titled `title` and types `text` after it, a
  /// key a turn of the main queue, through the field that holds both lines.
  private func enter(_ spec: String, _ workspace: Workspace) async {
    let parts = spec.split(separator: "|", maxSplits: 1).map(String.init)
    guard parts.count == 2, let (space, id) = await find(parts[0], workspace) else { return }
    let page = workspace.page(id, in: space)
    still { workspace.show(.page(id, space.id)) }
    await until { page.loaded || page.unavailable != nil }
    await until { page.body.loaded && page.body.editor != nil }
    page.body.editor?.lead.type("\n", at: nil)
    await turn()
    for character in parts[1] {
      page.body.editor?.lead.type(String(character), at: nil)
      await turn()
    }
    log.notice("drill enter typed \(parts[1].count, privacy: .public)")
    await page.settle()
    log.notice("drill enter settled")
  }

  /// Types `text` into the lead field of the page titled `title` at a UTF-16 offset, `⏎` an Enter and
  /// `⌫` a backspace.
  private func lead(_ spec: String, _ workspace: Workspace) async {
    let parts = spec.split(separator: "|", maxSplits: 2).map(String.init)
    guard parts.count == 3, let at = Int(parts[1]), let (space, id) = await find(parts[0], workspace) else { return }
    let page = workspace.page(id, in: space)
    still { workspace.show(.page(id, space.id)) }
    await until { page.loaded || page.unavailable != nil }
    await until { page.body.loaded && page.body.editor != nil }
    page.body.editor?.lead.type(parts[2].replacingOccurrences(of: "⏎", with: "\n"), at: at)
    await page.settle()
  }

  /// Makes a space of `kind` named `name`, unless one of that name is held.
  private func made(_ spec: String, _ workspace: Workspace) async {
    let parts = spec.split(separator: "|", maxSplits: 1).map(String.init)
    guard parts.count == 2, let kind = SpaceKind(rawValue: parts[0]) else { return }
    await loaded(workspace)
    guard !workspace.ordered.contains(where: { $0.name == parts[1] }) else { return }
    _ = await workspace.create(kind, title: parts[1])
    await until { workspace.ordered.contains { $0.name == parts[1] } }
  }

  /// Makes a page titled `title` in the space named `space`, its one block holding `text`.
  private func page(_ spec: String, _ workspace: Workspace) async {
    let parts = spec.split(separator: "|", maxSplits: 2).map(String.init)
    guard parts.count == 3 else { return }
    await loaded(workspace)
    await until { workspace.ordered.contains { $0.name == parts[0] } }
    guard let space = workspace.ordered.first(where: { $0.name == parts[0] }) else { return }
    await until { space.pages.status != .loadingFirstPage || space.pages.failed != nil }
    let client = workspace.client
    if let made = space.pages.results.first(where: { $0.name == parts[1] }) {
      hold(client, made.id)
      return
    }
    let sealed = space.kind == .private
    do {
      let page: PageID = try await client.mutation(
        "pages:create", with: ["space": space.id, "parent": nil, "after": nil, "title": parts[1]])
      // The page's `meta` row, which `blocks:insert` reads, stays on the device only while
      // `pages:get` lists it (docs/spec/sync/pages.yaml, Release).
      hold(client, page)
      _ = await answer(client, "pages:get", ["id": page])
      let block: [String: ConvexEncodable?] = [
        "space": space.id, "page": page, "parent": nil, "after": nil,
        "key": UUID().uuidString.lowercased(), "type": "paragraph",
        "props": JSON.object(sealed ? Typeset.base : [:]), "text": parts[2],
      ]
      let _: String = try await client.mutation("blocks:insert", with: block)
    } catch {
      log.error("page failed: \(describe(error), privacy: .public)")
    }
  }

  /// The reads the drill holds for the app's life, by query and arguments.
  private var held: [String: AnyCancellable] = [:]

  /// Holds page `id`'s reads as its open editor does (`PageModel`, `Body`), for the app's life, so
  /// the store keeps what they return (docs/spec/sync/pages.yaml, Release).
  private func hold(_ client: ConvexClient, _ id: PageID) {
    let reads: [(String, [String: ConvexEncodable?])] = [
      ("pages:get", ["id": id]),
      ("pages:outline", ["id": id]),
      ("pages:blocks", ["id": id, "paginationOpts": ["numItems": 64.0, "cursor": nil] as [String: ConvexEncodable?]]),
    ]
    for (name, args) in reads where held["\(name) \(id)"] == nil {
      held["\(name) \(id)"] = client.subscribe(to: name, with: args, yielding: JSON.self)
        .replaceError(with: .null).sink { _ in }
    }
  }

  /// Mints an editor's invite link to the space named `name`, as Share does, and logs its text.
  private func invite(_ name: String, _ app: AppModel, _ workspace: Workspace) async {
    await loaded(workspace)
    await until { workspace.ordered.contains { $0.name == name } }
    guard let space = workspace.ordered.first(where: { $0.name == name }) else { return }
    do {
      // A build with no site still mints a link; the step passes on only the text after `#`.
      let link = try await workspace.invite(space.id, as: .editor, site: app.site ?? "https://localhost")
      log.notice("drill invite \(link.split(separator: "#").last.map(String.init) ?? "", privacy: .public)")
    } catch {
      log.error("drill invite \(describe(error), privacy: .public)")
    }
  }

  /// Opens an invite's text and joins its space, as the invite screen's Join does.
  private func accept(_ text: String, _ workspace: Workspace) async {
    let unlocked: Unlocked
    do {
      guard let opened = try await workspace.open(invite: text) else { return log.notice("drill accept none") }
      unlocked = opened
    } catch {
      return log.notice("drill accept open \(String(describing: error), privacy: .public)")
    }
    // The invite screen's read, held while it joins (`Invited`): the join runs once the device holds it.
    let read: [String: ConvexEncodable?] = ["token": unlocked.token]
    held["invites:get \(unlocked.token)"] = workspace.client.subscribe(to: "invites:get", with: read, yielding: JSON.self)
      .replaceError(with: .null).sink { _ in }
    for await answer in workspace.client.subscribe(to: "invites:get", with: read, yielding: JSON.self)
      .replaceError(with: .null).values where answer != .null { break }
    do {
      let joined = try await workspace.join(unlocked.token)
      await until { workspace.ordered.contains { $0.id == joined } }
      log.notice("drill accept ok")
    } catch {
      log.notice("drill accept join \(String(describing: error), privacy: .public)")
    }
  }

  /// Makes a page titled `title` in the first shared space, with no blocks.
  private func blank(_ title: String, _ workspace: Workspace) async {
    await loaded(workspace)
    guard let space = workspace.ordered.first(where: { $0.kind == .shared }) else { return }
    do {
      let _: String = try await workspace.client.mutation(
        "pages:create", with: ["space": space.id, "parent": nil, "after": nil, "title": title])
    } catch {
      log.error("blank failed: \(describe(error), privacy: .public)")
    }
  }

  /// Returns once the main queue has run what was queued on it before.
  private func turn() async {
    await withCheckedContinuation { (resume: CheckedContinuation<Void, Never>) in
      DispatchQueue.main.async { resume.resume() }
    }
  }

  private func dump(_ workspace: Workspace) async {
    await loaded(workspace)
    let client = workspace.client
    let all = JSON.object(["numItems": .number(200), "cursor": .null])
    for space in workspace.ordered where space.kind == .shared {
      guard case .array(let pages)? = await answer(client, "pages:list", ["space": space.id, "paginationOpts": all])?["page"] else { continue }
      var shown: [String] = []
      for page in pages {
        guard case .string(let id)? = page["_id"] else { continue }
        let read = [
          await first(client, "pages:outline", ["id": id]),
          await first(client, "pages:blocks", ["id": id, "paginationOpts": all]),
        ]
        if let refused = read.compactMap({ result -> Error? in
          if case .failure(let error)? = result { return error } else { return nil }
        }).first {
          shown.append("\(page["title"]?.shown ?? "") => <refused \(describe(refused))>")
          continue
        }
        let outline = try? read[0]?.get()
        let rows = try? read[1]?.get()
        guard case .array(let orders)? = outline, orders.contains(where: { $0["parent"] == nil }) else {
          shown.append("\(page["title"]?.shown ?? "") => <no outline>")
          continue
        }
        var texts: [String: String] = [:]
        if case .array(let blocks)? = rows?["page"] {
          for block in blocks {
            if case .string(let key)? = block["_id"], case .string(let text)? = block["content"]?["text"] {
              texts[key] = block["text"] == .string(text) ? text : "\(text) <text \(block["text"]?.shown ?? "none")>"
            }
          }
        }
        var ordered: [String] = []
        if case .array(let orders)? = outline,
          case .array(let ids)? = orders.first(where: { $0["parent"] == nil })?["blocks"]
        {
          for case .string(let key) in ids { ordered.append(texts[key] ?? "<missing \(key)>") }
        }
        shown.append("\(page["title"]?.shown ?? "") => \(ordered.joined(separator: " / "))")
      }
      log.notice("dump \(space.name, privacy: .public): \(shown.sorted().joined(separator: " || "), privacy: .public)")
    }
  }

  /// Logs the session's links and, for each room, each member's held and heard turns and the user
  /// whose device carries them here.
  private func peers(_ app: AppModel, _ workspace: Workspace) async {
    var rooms: [String] = []
    for await report in workspace.client.watchPeers().values {
      rooms = report.map { room in
        "\(room.audience): " + room.members.map { "\($0.user) \($0.held)/\($0.heard) via \($0.via ?? "none")" }.joined(separator: ", ")
      }
      break
    }
    log.notice("peers session \(String(describing: app.session), privacy: .public) rooms \(rooms.joined(separator: " | "), privacy: .public)")
  }

  private func exchange(_ spec: String, _ workspace: Workspace) async {
    let parts = spec.split(separator: "|").map(String.init)
    guard parts.count == 4, let n = Int(parts[2]), let gap = Int(parts[3]),
      let (own, mine) = await find(parts[0], workspace), let (space, theirs) = await find(parts[1], workspace)
    else { return }
    let client = workspace.client
    // The page's blocks as its editor holds them (`Body`), so both reads answer from the store offline.
    let first = JSON.object(["numItems": .number(64), "cursor": .null])
    guard let rows = await answer(client, "pages:blocks", ["id": mine, "paginationOpts": first]),
      case .array(let blocks)? = rows["page"], case .string(let block)? = blocks.first?["key"],
      case .string(var shown)? = blocks.first?["content"]?["text"]
    else { return }
    let page = workspace.page(theirs, in: space)
    still { workspace.show(.page(theirs, space.id)) }
    await until { page.loaded || page.unavailable != nil }
    let watcher = Task { @MainActor in
      var seen = 0
      let read = client.subscribe(to: "pages:blocks", with: ["id": theirs, "paginationOpts": first], yielding: JSON.self)
      for await value in read.replaceError(with: .null).values {
        guard case .array(let rows)? = value["page"], case .string(let text)? = rows.first?["content"]?["text"] else { continue }
        let letters = text.filter(\.isLetter).count
        if letters > seen {
          seen = letters
          log.notice("drill saw \(seen, privacy: .public)")
        }
        if seen >= n { return }
      }
    }
    // Where a write stands on this device when it shows late: how far each room member's turns
    // reached the store (`held`), beside what the watch above shows (docs/spec/sync/peers.yaml, Observed).
    let rooms = Task { @MainActor in
      var last = ""
      for await report in client.watchPeers().values {
        let line = report.flatMap { $0.members.map { "\($0.held)/\($0.heard)" } }.joined(separator: " ")
        guard line != last else { continue }
        last = line
        log.notice("drill held \(line, privacy: .public)")
      }
    }
    defer { rooms.cancel() }
    let letters = Array("abcdefghijklmnopqrstuvwxyz")
    for at in 0..<n {
      let next = shown + String(letters[at % letters.count])
      log.notice("drill wrote \(at + 1, privacy: .public)")
      do {
        try await client.mutation("blocks:type", with: ["space": own.id, "block": block, "text": next, "base": shown])
        shown = next
      } catch {
        log.error("drill write failed: \(describe(error), privacy: .public)")
      }
      try? await Task.sleep(for: .milliseconds(gap))
    }
    await watcher.value
  }

  private func answer(_ client: ConvexClient, _ name: String, _ args: [String: ConvexEncodable?]) async -> JSON? {
    for await value in client.subscribe(to: name, with: args, yielding: JSON.self).replaceError(with: .null).values {
      return value
    }
    return nil
  }

  /// The query's first answer or its refusal, so a dump never prints a refused read as empty.
  private func first(
    _ client: ConvexClient, _ name: String, _ args: [String: ConvexEncodable?]
  ) async -> Result<JSON, Error>? {
    do {
      for try await value in client.subscribe(to: name, with: args, yielding: JSON.self).values {
        return .success(value)
      }
      return nil
    } catch {
      return .failure(error)
    }
  }

  private func loaded(_ workspace: Workspace) async {
    await until { workspace.spaces.status != .loadingFirstPage || workspace.spaces.failed != nil }
  }

  /// Runs `change` without the navigation's animation, so the next step never lands mid-transition.
  @discardableResult
  private func still<T>(_ change: () -> T) -> T {
    var transaction = Transaction()
    transaction.disablesAnimations = true
    return withTransaction(transaction, change)
  }
}
/// Counts each body a drill-counted view runs, so `scale.keys` and `scale.remote` report the renders
/// a keystroke or a remote change costs. The drill owns it and hands it to the views through the
/// environment; it is no observable, so counting a body never invalidates one.
@MainActor
final class Rendered {
  private(set) var counts: [String: Int] = [:]

  func count(_ name: String) {
    counts[name, default: 0] += 1
  }

  func delta(_ before: [String: Int]) -> String {
    counts.keys.sorted().map { "\($0)=\(counts[$0, default: 0] - before[$0, default: 0])" }.joined(separator: ",")
  }
}

extension EnvironmentValues {
  @Entry var rendered: Rendered?
}

/// The display's frames, awaited one at a time: each answers its timestamp.
@MainActor
private final class Ticker: NSObject {
  private var link: CADisplayLink?
  private var waiting: CheckedContinuation<CFTimeInterval, Never>?
  private(set) var budget = 1.0 / 60

  override init() {
    super.init()
    let link = CADisplayLink(target: self, selector: #selector(tick))
    link.add(to: .main, forMode: .common)
    self.link = link
  }

  @objc private func tick(_ link: CADisplayLink) {
    budget = link.targetTimestamp - link.timestamp
    waiting?.resume(returning: link.timestamp)
    waiting = nil
  }

  func next() async -> CFTimeInterval {
    await withCheckedContinuation { waiting = $0 }
  }

  func stop() {
    link?.invalidate()
    link = nil
  }
}

/// The scale drill (`-drill scale.<step>`), which `.rifts/scale` drives against a seeded account:
/// `home` logs when the space list first answers after launch, `list:<space>` shows a space and
/// logs when its pages answer and show, `scroll:<points>` scrolls the visible list to its end and
/// back at that many points a frame, logging frame times and memory, `create:<space>|<n>` makes
/// and opens `n` pages as Write does, `open:<space>|<n>` opens `n` of its pages,
/// `keys:<space>|<n>` types `n` keys into the title of the space's first page and logs the renders
/// each costs, and `remote:<space>|<n>` logs the renders each of the next `n` answers of the
/// space's pages costs.
extension Drill {
  fileprivate static let scaleLog = Logger(subsystem: "dev.convex.embedded.notes", category: "drill")

  func scale(_ step: String, _ app: AppModel, _ workspace: Workspace) async {
    let parts = step.split(separator: ":", maxSplits: 1, omittingEmptySubsequences: false).map(String.init)
    let argument = parts.count > 1 ? parts[1] : ""
    let pair = argument.split(separator: "|", maxSplits: 1, omittingEmptySubsequences: false).map(String.init)
    let count = pair.count > 1 ? Int(pair[1]) ?? 1 : 1
    let log = Self.scaleLog
    await until { workspace.spaces.status != .loadingFirstPage || workspace.spaces.failed != nil }
    switch parts[0] {
    case "home":
      let answered = Self.sinceLaunch()
      log.notice("drill scale home answered \(answered, format: .fixed(precision: 1), privacy: .public) spaces \(workspace.spaces.results.count, privacy: .public) failed \(workspace.spaces.failed.map(describe) ?? "none", privacy: .public) mem \(Self.footprint(), privacy: .public)")
      if workspace.spaces.failed != nil, case .failure(let error)? = await first(workspace.client, "spaces:list", ["paginationOpts": ["numItems": SpaceModel.batch, "cursor": nil] as [String: ConvexEncodable?]]) {
        log.notice("drill scale home refusal \(describe(error), privacy: .public) \(String(describing: error), privacy: .public)")
      }
      let ticker = Ticker()
      defer { ticker.stop() }
      _ = await ticker.next()
      _ = await ticker.next()
      log.notice("drill scale home shown \(Self.sinceLaunch(), format: .fixed(precision: 1), privacy: .public) mem \(Self.footprint(), privacy: .public)")
      let models = workspace.ordered
      await until { models.allSatisfy { $0.row.value != nil || $0.row.failed != nil } }
      _ = await ticker.next()
      log.notice("drill scale home counted \(Self.sinceLaunch(), format: .fixed(precision: 1), privacy: .public) failed \(models.count { $0.row.failed != nil }, privacy: .public) mem \(Self.footprint(), privacy: .public)")
    case "spaces":
      // `<prefix>|<n>`: n shared spaces named `<prefix><i>`, made as New space makes one.
      var made: [Double] = []
      for index in 0..<count {
        let start = ContinuousClock.now
        _ = await workspace.create(.shared, title: "\(pair[0])\(index)")
        made.append(Self.ms(start))
      }
      await until { app.connection.stance.unsent == 0 }
      let sorted = made.sorted()
      log.notice("drill scale spaces \(count, privacy: .public) p50 \(sorted.isEmpty ? 0 : sorted[sorted.count / 2], format: .fixed(precision: 1), privacy: .public) max \(sorted.last ?? 0, format: .fixed(precision: 1), privacy: .public) mem \(Self.footprint(), privacy: .public)")
    case "list":
      guard let space = workspace.ordered.first(where: { $0.name == argument }) else {
        return log.notice("drill scale list refused: no space \(argument, privacy: .public)")
      }
      let start = ContinuousClock.now
      still { workspace.show(.space(space.id)) }
      let top = space.level(nil)
      await until { top.status != .loadingFirstPage || top.failed != nil }
      let answered = Self.ms(start)
      let ticker = Ticker()
      defer { ticker.stop() }
      _ = await ticker.next()
      _ = await ticker.next()
      log.notice("drill scale list \(argument, privacy: .public) answered \(answered, format: .fixed(precision: 1), privacy: .public) shown \(Self.ms(start), format: .fixed(precision: 1), privacy: .public) rows \(space.tree.count, privacy: .public) failed \(top.failed.map(describe) ?? "none", privacy: .public) mem \(Self.footprint(), privacy: .public)")
    case "scroll":
      let shown = workspace.path.last.flatMap { route -> SpaceModel? in
        guard case .space(let id) = route else { return nil }
        return workspace.ordered.first { $0.id == id }
      }
      await scroll(CGFloat(Double(argument) ?? 40), shown?.level(nil))
    case "create":
      guard let space = workspace.ordered.first(where: { $0.name == pair[0] }) else { return }
      await until { space.level(nil).status != .loadingFirstPage }
      for index in 0..<count {
        let start = ContinuousClock.now
        do {
          let made: PageID = try await workspace.client.mutation(
            "pages:create", with: ["space": space.id, "parent": nil, "after": nil, "title": "Scale \(index)"])
          let answered = Self.ms(start)
          let page = workspace.page(made, in: space)
          still { workspace.show(.page(made, space.id)) }
          await until { page.loaded || page.unavailable != nil }
          let opened = Self.ms(start)
          await until { app.connection.stance.unsent == 0 }
          log.notice("drill scale create \(index, privacy: .public) answered \(answered, format: .fixed(precision: 1), privacy: .public) opened \(opened, format: .fixed(precision: 1), privacy: .public) settled \(Self.ms(start), format: .fixed(precision: 1), privacy: .public) mem \(Self.footprint(), privacy: .public)")
        } catch {
          log.notice("drill scale create \(index, privacy: .public) failed \(describe(error), privacy: .public)")
        }
        still { workspace.path = [.space(space.id)] }
      }
    case "open":
      guard let space = workspace.ordered.first(where: { $0.name == pair[0] }) else { return }
      await until { space.level(nil).status != .loadingFirstPage }
      let rows = space.level(nil).results
      guard !rows.isEmpty else { return }
      for index in 0..<count {
        let row = rows[(index * 7919) % rows.count]
        let start = ContinuousClock.now
        let page = workspace.page(row.id, in: space)
        still { workspace.show(.page(row.id, space.id)) }
        await until { page.loaded || page.unavailable != nil }
        log.notice("drill scale open \(index, privacy: .public) loaded \(Self.ms(start), format: .fixed(precision: 1), privacy: .public)")
        still { workspace.path = [.space(space.id)] }
      }
    case "keys":
      guard let space = workspace.ordered.first(where: { $0.name == pair[0] }) else { return }
      let top = space.level(nil)
      await until { top.status != .loadingFirstPage }
      guard let first = top.results.first else { return }
      let page = workspace.page(first.id, in: space)
      still { workspace.show(.page(first.id, space.id)) }
      await until { page.loaded || page.unavailable != nil }
      await until { app.connection.stance.unsent == 0 }
      for index in 0..<count {
        let before = rendered.counts
        let answered = top.answers
        let start = ContinuousClock.now
        page.type(page.title.draft + "k")
        await page.title.settle()
        await until { app.connection.stance.unsent == 0 }
        log.notice("drill scale key \(index, privacy: .public) settled \(Self.ms(start), format: .fixed(precision: 1), privacy: .public) answers \(top.answers - answered, privacy: .public) renders \(self.rendered.delta(before), privacy: .public)")
      }
    case "remote":
      guard let space = workspace.ordered.first(where: { $0.name == pair[0] }) else { return }
      let top = space.level(nil)
      await until { top.status != .loadingFirstPage }
      log.notice("drill scale remote ready")
      for index in 0..<count {
        let before = rendered.counts
        let answers = top.answers
        // `answers` is no observed value: the predicate reads `status` and `results`, which move with it.
        await until {
          _ = top.status
          _ = top.results
          return top.answers > answers
        }
        let ticker = Ticker()
        defer { ticker.stop() }
        _ = await ticker.next()
        _ = await ticker.next()
        log.notice("drill scale remote \(index, privacy: .public) renders \(self.rendered.delta(before), privacy: .public)")
      }
    default:
      log.notice("drill scale refused: no step \(step, privacy: .public)")
    }
  }

  /// Scrolls the largest visible list to its end and back, `speed` points a frame. At the end,
  /// while `level` has more, it waits for the next page to land, asking for it as a person would
  /// unless the list's own last row already did, and turns at the first frame at the end in which
  /// the list grew no further. Only frames that moved the list are counted; `pages` counts the
  /// pages that landed at the end, each logged with the rows it rendered.
  private func scroll(_ speed: CGFloat, _ level: Pages<PageRow>?) async {
    let log = Self.scaleLog
    let windows = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.flatMap(\.windows)
    var found: [UIScrollView] = []
    func walk(_ view: UIView) {
      if let scroller = view as? UIScrollView, scroller.window != nil, !scroller.isHidden, scroller.bounds.height > 200 {
        found.append(scroller)
      }
      view.subviews.forEach(walk)
    }
    windows.filter(\.isKeyWindow).forEach(walk)
    guard let scroller = found.max(by: { $0.contentSize.height < $1.contentSize.height }) else {
      return log.notice("drill scale scroll refused: no list")
    }
    let before = rendered.counts
    let ticker = Ticker()
    defer { ticker.stop() }
    let top = -scroller.adjustedContentInset.top
    var offset = top
    scroller.setContentOffset(CGPoint(x: 0, y: offset), animated: false)
    var last = await ticker.next()
    var frames: [Double] = []
    let startMemory = Self.footprint()
    var peak = startMemory
    var down = true
    var reached: CGFloat?
    var turned = 0.0
    var pages = 0
    while true {
      let bottom = scroller.contentSize.height - scroller.bounds.height + scroller.adjustedContentInset.bottom
      if down {
        if offset >= bottom {
          if let level, level.more, level.failed == nil {
            let landing = rendered.counts
            let asked = ContinuousClock.now
            if level.status == .canLoadMore { level.loadMore() }
            await until { level.status != .loadingMore || level.failed != nil }
            let waited = Self.ms(asked)
            pages += 1
            _ = await ticker.next()
            log.notice("drill scale landed \(pages, privacy: .public) rows \(level.results.count, privacy: .public) waited \(waited, format: .fixed(precision: 1), privacy: .public) renders \(self.rendered.delta(landing), privacy: .public)")
            reached = nil
          } else if reached == bottom {
            down = false
            turned = offset
            continue
          } else {
            reached = bottom
          }
          last = await ticker.next()
          continue
        }
        offset = min(offset + speed, bottom)
      } else {
        if offset <= top { break }
        offset = max(offset - speed, top)
      }
      scroller.setContentOffset(CGPoint(x: 0, y: offset), animated: false)
      let now = await ticker.next()
      frames.append((now - last) * 1000)
      last = now
      if frames.count % 30 == 0 { peak = max(peak, Self.footprint()) }
    }
    guard !frames.isEmpty else { return log.notice("drill scale scroll refused: the list fits its screen") }
    let budget = ticker.budget * 1000
    let sorted = frames.sorted()
    let at = { (fraction: Double) in sorted[min(sorted.count - 1, Int(Double(sorted.count) * fraction))] }
    let hitches = frames.filter { $0 > budget * 1.5 }
    let hitched = hitches.reduce(0) { $0 + ($1 - budget) }
    let seconds = frames.reduce(0, +) / 1000
    log.notice("drill scale scroll frames \(frames.count, privacy: .public) pages \(pages, privacy: .public) height \(turned, format: .fixed(precision: 0), privacy: .public) budget \(budget, format: .fixed(precision: 2), privacy: .public) p50 \(at(0.5), format: .fixed(precision: 2), privacy: .public) p99 \(at(0.99), format: .fixed(precision: 2), privacy: .public) max \(sorted.last ?? 0, format: .fixed(precision: 2), privacy: .public) hitches \(hitches.count, privacy: .public) hitchMsPerS \(hitched / max(seconds, 0.001), format: .fixed(precision: 1), privacy: .public) mem \(startMemory, privacy: .public) peak \(peak, privacy: .public) end \(Self.footprint(), privacy: .public) renders \(self.rendered.delta(before), privacy: .public)")
  }

  fileprivate static func ms(_ start: ContinuousClock.Instant) -> Double {
    let elapsed = start.duration(to: .now)
    return Double(elapsed.components.seconds) * 1000 + Double(elapsed.components.attoseconds) / 1e15
  }

  /// Milliseconds since the process started, as the kernel records its start.
  fileprivate static func sinceLaunch() -> Double {
    var info = kinfo_proc()
    var size = MemoryLayout<kinfo_proc>.stride
    var mib: [Int32] = [CTL_KERN, KERN_PROC, KERN_PROC_PID, getpid()]
    guard sysctl(&mib, 4, &info, &size, nil, 0) == 0 else { return -1 }
    let start = info.kp_proc.p_starttime
    var now = timeval()
    gettimeofday(&now, nil)
    return Double(now.tv_sec - start.tv_sec) * 1000 + Double(now.tv_usec - start.tv_usec) / 1000
  }

  /// The process's physical footprint in MiB, what iOS kills an app on.
  fileprivate static func footprint() -> Int {
    var info = task_vm_info_data_t()
    var count = mach_msg_type_number_t(MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<natural_t>.size)
    let result = withUnsafeMutablePointer(to: &info) {
      $0.withMemoryRebound(to: integer_t.self, capacity: Int(count)) {
        task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), $0, &count)
      }
    }
    return result == KERN_SUCCESS ? Int(info.phys_footprint >> 20) : -1
  }
}
#endif
