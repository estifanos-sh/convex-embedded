import ConvexMobile
import SwiftUI

/// One search over every space: a shared space's titles and block text through its search
/// indexes, a private space's titles matched on this device, since no index of the deployment can
/// read an envelope (`demos/notes/lib/workspace.ts`, `opened`). Each keystroke replaces the
/// queries; the results shown are the newest search whose first pages have answered.
@MainActor @Observable
final class Search {
  struct Found: Equatable {
    var pages: [(space: SpaceModel, page: PageRow)] = []
    var hits: [(space: SpaceModel, hit: Hit)] = []
    var loading = false

    static func == (a: Found, b: Found) -> Bool {
      a.loading == b.loading && a.pages.map(\.page.id) == b.pages.map(\.page.id)
        && a.hits.map(\.hit.id) == b.hits.map(\.hit.id)
    }
  }

  var query = "" {
    didSet { if query != oldValue { reopen() } }
  }
  private(set) var found = Found()
  @ObservationIgnored private let workspace: Workspace
  @ObservationIgnored private var titles: [String: Pages<PageRow>] = [:]
  @ObservationIgnored private var texts: [String: Pages<Hit>] = [:]

  init(workspace: Workspace) {
    self.workspace = workspace
  }

  private var words: [String] {
    query.lowercased().split(whereSeparator: \.isWhitespace).map(String.init)
  }

  /// Searches every space the workspace holds now, again when its spaces change.
  func reopen() {
    close()
    let text = query.trimmingCharacters(in: .whitespaces)
    guard !text.isEmpty else {
      found = Found()
      return
    }
    for space in workspace.ordered where space.kind == .shared {
      let args: [String: ConvexEncodable?] = ["space": space.id, "query": text]
      let pages = Pages<PageRow>(workspace.client, "pages:search", args, numItems: 20)
      let hits = Pages<Hit>(workspace.client, "blocks:search", args, numItems: 20)
      pages.changed = { [weak self] in self?.gather() }
      hits.changed = { [weak self] in self?.gather() }
      titles[space.id] = pages
      texts[space.id] = hits
    }
    gather()
  }

  private func gather() {
    var next = Found()
    next.loading = workspace.spaces.status == .loadingFirstPage
    let words = words
    for space in workspace.ordered {
      if space.kind == .private {
        for page in space.pages.results where page.trashedAt == nil {
          let held = page.name.lowercased().split(whereSeparator: \.isWhitespace)
          if words.allSatisfy({ word in held.contains { $0.hasPrefix(word) } }) { next.pages.append((space, page)) }
        }
        continue
      }
      guard let pages = titles[space.id], let hits = texts[space.id] else { continue }
      if pages.status == .loadingFirstPage || hits.status == .loadingFirstPage { next.loading = true }
      next.pages += pages.results.filter { $0.trashedAt == nil }.map { (space, $0) }
      next.hits += hits.results.map { (space, $0) }
    }
    if next != found { found = next }
  }

  func close() {
    for pages in titles.values { pages.close() }
    for hits in texts.values { hits.close() }
    titles = [:]
    texts = [:]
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
      if !found.pages.isEmpty {
        Section {
          ForEach(found.pages, id: \.page.id) { item in
            Button {
              open(item.page.id)
            } label: {
              VStack(alignment: .leading, spacing: 2) {
                Text(item.page.label).foregroundStyle(Theme.contentPrimary)
                Text(item.space.name).font(.subheadline).foregroundStyle(Theme.contentSecondary)
              }
              .frame(maxWidth: .infinity, alignment: .leading)
              .contentShape(.rect)
            }
            .buttonStyle(.plain)
          }
        } header: {
          Header("Pages")
        }
        .paper()
      }
      if !found.hits.isEmpty {
        Section {
          ForEach(found.hits, id: \.hit.id) { item in
            Button {
              open(item.hit.page)
            } label: {
              VStack(alignment: .leading, spacing: 2) {
                Text(item.space.row(item.hit.page)?.label ?? "Untitled").foregroundStyle(Theme.contentPrimary)
                Text(search.snippet(item.hit.text))
                  .font(.subheadline).foregroundStyle(Theme.contentSecondary)
                  .lineLimit(2)
              }
              .frame(maxWidth: .infinity, alignment: .leading)
              .contentShape(.rect)
            }
            .buttonStyle(.plain)
          }
        } header: {
          Header("In pages")
        }
        .paper()
      }
    }
    .grouped()
    .overlay {
      if search.query.trimmingCharacters(in: .whitespaces).isEmpty {
        EmptyState(title: "Search your notes", message: "Find pages by their title, and by the words in them.")
      } else if found.pages.isEmpty, found.hits.isEmpty {
        if found.loading {
          LoadingState()
        } else {
          EmptyState(title: "Nothing found", message: "No page holds “\(search.query)”.")
        }
      }
    }
    .onChange(of: workspace.ordered.map(\.id)) { search.reopen() }
  }

  private func open(_ page: String) {
    close()
    workspace.show(.page(page))
  }
}

/// Every space's trashed pages, newest first, each restorable or deleted for good.
struct TrashScreen: View {
  let workspace: Workspace
  @State private var trashed: [String: Pages<PageRow>] = [:]
  @State private var purging: PageRow?

  var body: some View {
    let rows = workspace.ordered.flatMap { space in
      (trashed[space.id]?.results ?? []).map { (space: space, page: $0) }
    }
    .sorted { ($0.page.trashedAt ?? 0) > ($1.page.trashedAt ?? 0) }
    let loading =
      workspace.spaces.status == .loadingFirstPage
      || trashed.values.contains { $0.status == .loadingFirstPage && $0.failed == nil }
    Group {
      if rows.isEmpty {
        if loading {
          LoadingState()
        } else {
          EmptyState(title: "Trash is empty", message: "Pages you move to Trash stay here for 30 days, then are deleted for good.")
        }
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
                if item.space.editable {
                  Button("Restore", systemImage: Icon.restore.symbol) { Task { await workspace.restore(item.page.id) } }
                  Button("Delete for good", systemImage: Icon.trash.symbol, role: .destructive) { purging = item.page }
                }
              }
              .swipeActions(edge: .leading) {
                if item.space.editable {
                  Button("Restore", systemImage: Icon.restore.symbol) { Task { await workspace.restore(item.page.id) } }
                    .tint(Theme.accentBase)
                }
              }
              .swipeActions(edge: .trailing) {
                if item.space.editable {
                  Button("Delete", systemImage: Icon.trash.symbol, role: .destructive) { purging = item.page }
                }
              }
            }
          } footer: {
            Footer("Swipe right to restore a page, left to delete it for good.")
          }
          .paper()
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
    .onAppear {
      for space in workspace.ordered where trashed[space.id] == nil {
        trashed[space.id] = Pages(workspace.client, "pages:trashed", ["space": space.id], numItems: 64)
      }
    }
    .onDisappear {
      for pages in trashed.values { pages.close() }
      trashed = [:]
    }
  }
}
