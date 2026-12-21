import ConvexEmbedded
import SwiftUI

/// One search over every space: a shared space's titles and block text through its search
/// indexes, a private space's titles matched on this device, since no index of the deployment can
/// read an envelope (`demos/notes/lib/workspace.ts`, `opened`). Each keystroke replaces the
/// queries; the results shown are the newest search whose first pages have answered.
@MainActor @Observable
final class Search {
  /// What the query finds: nothing while it is blank, a wait while the caller's spaces have not
  /// answered, then the matches so far and whether a page is ahead that may hold more, a read
  /// still on its first page among them.
  enum Found {
    case blank
    case asked
    case matched(pages: [(space: SpaceModel, page: PageRow)], hits: [(space: SpaceModel, hit: Hit)], more: Bool)
  }

  var query = "" {
    didSet { if query != oldValue { reopen() } }
  }
  @ObservationIgnored private let workspace: Workspace
  private var reads: [SpaceID: (titles: Pages<PageRow>, texts: Pages<Hit>)] = [:]

  init(workspace: Workspace) {
    self.workspace = workspace
  }

  private var words: [String] {
    query.lowercased().split(whereSeparator: \.isWhitespace).map(String.init)
  }

  /// Searches every space the workspace holds now, from the first page.
  func reopen() {
    close()
    open()
  }

  /// Searches each space the workspace listed since, as its spaces read on, and closes the
  /// searches of spaces it no longer lists.
  func open() {
    let listed = Set(workspace.ordered.map(\.id))
    for (id, (pages, hits)) in reads where !listed.contains(id) {
      pages.close()
      hits.close()
      reads[id] = nil
    }
    let text = query.trimmingCharacters(in: .whitespaces)
    guard !text.isEmpty else { return }
    for space in workspace.ordered where space.kind == .shared && reads[space.id] == nil {
      let args: [String: ConvexEncodable?] = ["space": space.id, "query": text]
      let pages = Pages<PageRow>(workspace.client, "pages:search", args, numItems: Lists.page)
      let hits = Pages<Hit>(workspace.client, "blocks:search", args, numItems: Lists.page)
      reads[space.id] = (pages, hits)
    }
  }

  var found: Found {
    let words = words
    guard !words.isEmpty else { return .blank }
    guard workspace.spaces.status != .loadingFirstPage else { return .asked }
    var pages: [(space: SpaceModel, page: PageRow)] = []
    var hits: [(space: SpaceModel, hit: Hit)] = []
    var more = workspace.spaces.more
    for space in workspace.ordered {
      if space.kind == .private {
        more = more || space.pages.more || space.pages.status == .loadingFirstPage
        for page in space.pages.results where page.trashedAt == nil {
          guard let name = page.title.opened else { continue }
          let held = name.lowercased().split(whereSeparator: \.isWhitespace)
          if words.allSatisfy({ word in held.contains { $0.hasPrefix(word) } }) { pages.append((space, page)) }
        }
        continue
      }
      guard let (titles, texts) = reads[space.id] else {
        more = true
        continue
      }
      more = more || titles.status == .loadingFirstPage || texts.status == .loadingFirstPage || titles.more || texts.more
      pages += titles.results.filter { $0.trashedAt == nil }.map { (space, $0) }
      hits += texts.results.map { (space, $0) }
    }
    return .matched(pages: pages, hits: hits, more: more)
  }

  /// How many times each read the results come from moved, which `Further` is keyed by.
  var answers: [Int] {
    workspace.ordered.reduce([workspace.spaces.answers]) { all, space in
      if space.kind == .private { return all + [space.pages.answers] }
      guard let (pages, hits) = reads[space.id] else { return all }
      return all + [pages.answers, hits.answers]
    }
  }

  /// Reads the next page of every read the results come from that has one.
  func loadMore() {
    if workspace.spaces.status == .canLoadMore { workspace.spaces.loadMore() }
    for space in workspace.ordered {
      if space.kind == .private {
        if space.pages.status == .canLoadMore { space.pages.loadMore() }
        continue
      }
      guard let (pages, hits) = reads[space.id] else { continue }
      if pages.status == .canLoadMore { pages.loadMore() }
      if hits.status == .canLoadMore { hits.loadMore() }
    }
  }

  func close() {
    for (pages, hits) in reads.values {
      pages.close()
      hits.close()
    }
    reads.removeAll()
  }

  /// The line of `text` around the first word of the query it holds, the match's range in it.
  func snippet(_ text: String) -> AttributedString {
    let context = 40
    guard let range = words.lazy.compactMap({ text.range(of: $0, options: .caseInsensitive) }).first else {
      return AttributedString(String(text.prefix(2 * context)))
    }
    let start = text.index(range.lowerBound, offsetBy: -context, limitedBy: text.startIndex) ?? text.startIndex
    let end = text.index(range.upperBound, offsetBy: context, limitedBy: text.endIndex) ?? text.endIndex
    var shown = AttributedString((start > text.startIndex ? "…" : "") + String(text[start..<range.lowerBound]))
    var match = AttributedString(String(text[range]))
    match.font = .subheadline.weight(.semibold)
    match.foregroundColor = Theme.contentPrimary
    shown += match
    shown += AttributedString(String(text[range.upperBound..<end]) + (end < text.endIndex ? "…" : ""))
    return shown
  }
}

/// The search sheet: one field, results grouped Pages and In pages.
struct SearchScreen: View {
  let workspace: Workspace
  let query: String
  @State private var search: Search?
  @Environment(\.dismiss) private var dismiss

  var body: some View {
    NavigationStack {
      Group {
        if let search {
          SearchResults(workspace: workspace, search: search) { dismiss() }
            .searchable(text: Bindable(search).query, placement: .navigationBarDrawer(displayMode: .always), prompt: "Search")
        } else {
          LoadingState()
        }
      }
      .background(Theme.backgroundPrimary)
      .navigationTitle("Search")
      .navigationBarTitleDisplayMode(.inline)
      .toolbar {
        ToolbarItem(placement: .cancellationAction) { Button("Done") { dismiss() } }
      }
    }
    .onAppear {
      guard search == nil else { return }
      let opened = Search(workspace: workspace)
      opened.query = query
      search = opened
    }
    .onDisappear { search?.close() }
  }
}

/// What the search finds, grouped Pages and In pages: the search sheet's list, and home's while
/// its field holds a query.
struct SearchResults: View {
  let workspace: Workspace
  @Bindable var search: Search
  var close: () -> Void = {}

  var body: some View {
    let found = search.found
    List {
      if case .matched(let pages, let hits, let more) = found {
        matches(pages, hits)
        Further(more: more, answers: search.answers) { search.loadMore() }
      }
    }
    .grouped()
    .overlay {
      switch found {
      case .blank:
        EmptyState(title: "Search", message: "Find pages by their title, and by the words in them.")
      case .asked:
        LoadingState()
      case .matched(let pages, let hits, let more):
        if pages.isEmpty, hits.isEmpty, !more {
          EmptyState(title: "Nothing found", message: "No page holds “\(search.query)”.")
        }
      }
    }
    .onChange(of: workspace.ordered.map(\.id)) { search.open() }
  }

  @ViewBuilder
  private func matches(_ pages: [(space: SpaceModel, page: PageRow)], _ hits: [(space: SpaceModel, hit: Hit)]) -> some View {
    if !pages.isEmpty {
      Section {
        ForEach(pages, id: \.page.id) { item in
          Button {
            open(item.page.id, in: item.space)
          } label: {
            PageLabel(icon: item.page.icon, name: item.page.shown, detail: Text(item.space.name))
            .frame(maxWidth: .infinity, alignment: .leading)
            .contentShape(.rect)
          }
          .buttonStyle(.plain)
        }
      } header: {
        Header("Pages")
      }
    }
    if !hits.isEmpty {
      Section {
        ForEach(hits, id: \.hit.id) { item in
          Button {
            open(item.hit.page, in: item.space)
          } label: {
            let page = item.space.row(item.hit.page)
            PageLabel(icon: page?.icon, name: page?.shown ?? "Untitled", detail: Text(search.snippet(item.hit.text)), lines: 2)
            .frame(maxWidth: .infinity, alignment: .leading)
            .contentShape(.rect)
          }
          .buttonStyle(.plain)
        }
      } header: {
        Header("In pages")
      }
    }
  }

  private func open(_ page: PageID, in space: SpaceModel) {
    close()
    workspace.show(.page(page, space.id))
  }
}

/// Every space's trashed pages, newest first, each restorable or deleted for good.
struct TrashScreen: View {
  let workspace: Workspace
  @State private var trashed: [SpaceID: Pages<PageRow>] = [:]
  @State private var purging: PageRow?

  var body: some View {
    let rows = workspace.ordered.flatMap { space in
      (trashed[space.id]?.results ?? []).map { (space: space, page: $0) }
    }
    .sorted { ($0.page.trashedAt ?? 0) > ($1.page.trashedAt ?? 0) }
    let loading =
      workspace.spaces.status == .loadingFirstPage
      || workspace.ordered.contains { space in
        trashed[space.id].map { $0.status == .loadingFirstPage } ?? true
      }
    let more = workspace.spaces.more || trashed.values.contains(where: \.more)
    Group {
      if rows.isEmpty, loading {
        LoadingState()
      } else if rows.isEmpty, !more {
        EmptyState(title: "Trash is empty", message: "Pages you move to Trash stay here for 30 days, then are deleted for good.")
      } else {
        List {
          Section {
            ForEach(rows, id: \.page.id) { item in
              VStack(alignment: .leading, spacing: 2) {
                Text(item.page.label).foregroundStyle(Theme.contentPrimary)
                Text("Moved from \(item.space.name) \(relative(item.page.trashedAt ?? 0))")
                  .font(.subheadline).foregroundStyle(Theme.contentSecondary)
              }
              .padding(.vertical, 2)
              .contextMenu {
                if item.space.writable {
                  Button("Restore", systemImage: Icon.restore.symbol) { Task { await workspace.restore(item.page.id) } }
                  Button("Delete for good", systemImage: Icon.trash.symbol, role: .destructive) { purging = item.page }
                }
              }
              .swipeActions(edge: .leading) {
                if item.space.writable {
                  Button("Restore", systemImage: Icon.restore.symbol) { Task { await workspace.restore(item.page.id) } }
                    .labelStyle(.iconOnly)
                    .tint(.blue)
                }
              }
              .swipeActions(edge: .trailing) {
                if item.space.writable {
                  Button("Delete for good", systemImage: Icon.trash.symbol) { purging = item.page }
                    .labelStyle(.iconOnly)
                    .tint(.red)
                }
              }
            }
            Further(more: more, answers: [workspace.spaces.answers] + workspace.ordered.compactMap { trashed[$0.id]?.answers }) {
              if workspace.spaces.status == .canLoadMore { workspace.spaces.loadMore() }
              for pages in trashed.values where pages.status == .canLoadMore { pages.loadMore() }
            }
          } footer: {
            Footer("Swipe right to restore a page, left to delete it for good.")
          }
        }
        .grouped()
      }
    }
    .background(Theme.backgroundPrimary)
    .navigationTitle("Trash")
    .confirmationDialog(
      "Delete “\(purging?.shown ?? "")” for good?",
      isPresented: Binding(get: { purging != nil }, set: { if !$0 { purging = nil } }),
      titleVisibility: .visible
    ) {
      Button("Delete for good", role: .destructive) {
        if let page = purging { Task { await workspace.purge(page.id) } }
      }
    } message: {
      Text("It goes with its pages inside, its files and its comments, on every device. This can't be undone.")
    }
    .onAppear(perform: open)
    .onChange(of: workspace.ordered.map(\.id)) { open() }
    .onDisappear {
      for pages in trashed.values { pages.close() }
      trashed = [:]
    }
  }

  /// Reads the trash of every space the workspace holds, including one that arrived after Trash
  /// opened, and closes the reads of spaces it no longer holds.
  private func open() {
    let listed = Set(workspace.ordered.map(\.id))
    for (id, pages) in trashed where !listed.contains(id) {
      pages.close()
      trashed[id] = nil
    }
    for space in workspace.ordered where trashed[space.id] == nil {
      trashed[space.id] = Pages(workspace.client, "pages:trashed", ["space": space.id], numItems: Lists.page)
    }
  }
}
