import ConvexMobile
import SwiftUI

/// One page (arch/demo-workspace.md §8.2): the breadcrumb and actions in the bar, then on the
/// canvas a text column of at most 720 with the page's icon, title, properties and blocks. History
/// is the inspector beside it on a wide screen and a sheet on a phone. Each part reads only the
/// state it shows, so a keystroke renders the field it changed.
struct PageScreen: View {
  let app: AppModel
  let workspace: Workspace
  @Bindable var page: PageModel
  @Environment(\.horizontalSizeClass) private var size
  @FocusState private var focus: Bool

  var body: some View {
    let wide = size == .regular
    ZStack {
      Theme.backgroundSecondary.ignoresSafeArea()
      if let failed = page.unavailable {
        if let kind = SealedState.of(failed, lock: workspace.lock) {
          VStack {
            SealedState(kind: kind).frame(maxWidth: Theme.layoutColumn)
            if kind == .locked {
              Button("Unlock this device") { workspace.show(.devices) }.padding(.top, Theme.spaceSm)
            }
          }
          .padding(wide ? Theme.spaceXxxl : Theme.spaceLg)
        } else {
          EmptyState(
            icon: .refused, title: "Page unavailable", message: failed.message, action: ("Try again", page.reopen))
        }
      } else if page.loaded {
        canvas(wide: wide).transition(.opacity)
      } else {
        LoadingState()
      }
    }
    .animation(.easeOut(duration: Theme.motionStandard), value: page.loaded)
    .navigationTitle(wide ? "" : (page.row?.shown ?? ""))
    .navigationBarTitleDisplayMode(.inline)
    .toolbarBackground(Theme.backgroundSecondary, for: .navigationBar)
    .toolbar {
      if wide {
        ToolbarItem(placement: .topBarLeading) { Breadcrumb(workspace: workspace, page: page) }
      }
      ToolbarItemGroup(placement: .topBarTrailing) { PageActions(workspace: workspace, page: page, wide: wide) }
    }
    .modifier(HistoryPanel(page: page, wide: wide))
    .sheet(isPresented: $page.discussing, onDismiss: page.closeComments) {
      CommentsSheet(workspace: workspace, page: page)
    }
  }

  private func canvas(wide: Bool) -> some View {
    VStack(alignment: .leading, spacing: 0) {
      VStack(alignment: .leading, spacing: Theme.spaceSm) {
        IconPicker(page: page)
        TitleField(page: page, focus: $focus)
        Properties(page: page)
        PageBanner(page: page)
      }
      .padding(.horizontal, wide ? Theme.spaceXxxl : Theme.spaceLg)
      .padding(.top, wide ? Theme.spaceXxl : Theme.spaceSm)
      .padding(.bottom, Theme.spaceXxl - Theme.spaceSm)
      BlockEditor(content: page.body, perf: app.perf)
        .padding(.horizontal, wide ? Theme.spaceXxxl - Theme.spaceLg : 0)
    }
    .frame(maxWidth: Theme.layoutColumn + (wide ? 2 * Theme.spaceXxxl : 0))
    .frame(maxWidth: .infinity)
  }
}

/// History beside the page on a wide screen, as a sheet on a phone (§8.2, History). A page
/// carrying `.inspector` on a phone's stack is never pushed, and the stack's next change traps.
private struct HistoryPanel: ViewModifier {
  @Bindable var page: PageModel
  let wide: Bool

  func body(content: Content) -> some View {
    if wide {
      content.inspector(isPresented: $page.history) {
        HistoryInspector(page: page)
          .inspectorColumnWidth(Theme.layoutInspector)
      }
    } else {
      content.sheet(isPresented: $page.history) {
        HistoryInspector(page: page)
          .presentationDetents([.medium, .large])
      }
    }
  }
}

/// Space › parent › page, in label type.
private struct Breadcrumb: View {
  let workspace: Workspace
  let page: PageModel

  var body: some View {
    let space = page.space
    HStack(spacing: Theme.spaceXs) {
      if space.kind == .private {
        Image(.locked).font(.system(size: 11)).foregroundStyle(Theme.statusSealed)
      }
      crumb(space.name, space.home)
      ForEach(space.ancestors(page.id), id: \.self) { above in
        separator
        crumb(space.row(above)?.shown ?? "Untitled", above)
      }
      if page.id != space.home {
        separator
        Text(page.row?.shown ?? "")
          .foregroundStyle(Theme.contentPrimary)
      }
    }
    .font(.figtree(Theme.sizeLabel, .medium))
    .lineLimit(1)
  }

  private var separator: some View {
    Text("›").foregroundStyle(Theme.contentTertiary)
  }

  private func crumb(_ title: String, _ id: String?) -> some View {
    Button(title) { if let id { workspace.show(.page(id)) } }
      .buttonStyle(.plain)
      .foregroundStyle(Theme.contentSecondary)
  }
}

/// Share, Favorite, History and the rest under `…`; on a phone everything but Share folds into it.
private struct PageActions: View {
  let workspace: Workspace
  let page: PageModel
  let wide: Bool
  @State private var trashing = false

  var body: some View {
    let favorite = workspace.pinned.contains(page.id)
    Button("Share", systemImage: Icon.invite.symbol) { workspace.sheet = .share(page.space.id) }
    if wide {
      Button(favorite ? "Remove from Favorites" : "Add to Favorites", systemImage: favorite ? Icon.favorited.symbol : Icon.favorite.symbol) {
        Task { await workspace.toggleFavorite(page.id) }
      }
      Button("History", systemImage: Icon.history.symbol) { page.history.toggle() }
        .keyboardShortcut("h", modifiers: [.command, .shift])
    }
    Menu("More", systemImage: Icon.more.symbol) {
      if !wide {
        Button(favorite ? "Remove from Favorites" : "Add to Favorites", systemImage: favorite ? Icon.favorited.symbol : Icon.favorite.symbol) {
          Task { await workspace.toggleFavorite(page.id) }
        }
        Button("History", systemImage: Icon.history.symbol) { page.history = true }
      }
      Button("Comments", systemImage: Icon.comment.symbol) { page.discussing = true }
      if page.space.editable {
        Button(page.locked ? "Unlock page" : "Lock page", systemImage: page.locked ? "lock.open" : Icon.locked.symbol) {
          Task { await page.lock(!page.locked) }
        }
        .keyboardShortcut("l", modifiers: [.command, .shift])
        if page.id != page.space.home {
          Divider()
          Button("Move to Trash", systemImage: Icon.trash.symbol, role: .destructive) { trashing = true }
        }
      }
    }
    .disabled(page.row == nil)
    .confirmationDialog("Move this page to Trash?", isPresented: $trashing, titleVisibility: .visible) {
      Button("Move to Trash", role: .destructive) { Task { await workspace.trash(page.id) } }
    } message: {
      Text("It stays in Trash for 30 days, with its subpages, until you restore it or delete it forever.")
    }
  }
}

/// The page's emoji, or a quiet button to add one.
private struct IconPicker: View {
  let page: PageModel

  private static let choices = ["📄", "📝", "📌", "💡", "🚀", "📚", "✅", "🗂️", "🎯", "🧭", "🌱", "🏠"]

  var body: some View {
    Menu {
      ForEach(Self.choices, id: \.self) { choice in
        Button(choice) { Task { await page.icon(choice) } }
      }
      if page.row?.icon != nil {
        Divider()
        Button("Remove icon", role: .destructive) { Task { await page.icon(nil) } }
      }
    } label: {
      if let icon = page.row?.icon, !icon.isEmpty {
        Text(icon).font(.system(size: 44))
      } else {
        Label("Add icon", systemImage: "face.smiling")
          .font(.figtree(Theme.sizeFootnote, .medium))
          .foregroundStyle(Theme.contentTertiary)
      }
    }
    .disabled(!page.editable)
  }
}

private struct TitleField: View {
  let page: PageModel
  var focus: FocusState<Bool>.Binding

  var body: some View {
    let draft = page.title.draft
    TextField("Untitled", text: Binding(get: { draft }, set: page.type), axis: .vertical)
      .font(.figtree(Theme.sizeDisplay, .bold))
      .tracking(Theme.sizeDisplay * Theme.trackingDisplay)
      .foregroundStyle(Theme.contentPrimary)
      .focused(focus)
      .submitLabel(.next)
      .disabled(!page.editable)
      .onSubmit {
        focus.wrappedValue = false
        page.body.focusStart?()
      }
      .accessibilityLabel("Page title")
  }
}

/// Tags as wash chips, the lock and private badges. Tags are a collaborative set written as a
/// plain value, so tags added on different devices are all kept.
private struct Properties: View {
  let page: PageModel
  @State private var tag = ""

  var body: some View {
    ScrollView(.horizontal, showsIndicators: false) {
      HStack(spacing: Theme.spaceSm) {
        if page.space.kind == .private {
          badge(.locked, "Private", Theme.statusSealed, Theme.statusBackgroundSealed)
        }
        if page.locked {
          badge(.locked, "Locked", Theme.contentSecondary, Theme.backgroundInset)
        }
        ForEach((page.meta?.tags ?? []).sorted(), id: \.self) { held in
          Chip(text: held, remove: page.editable ? { Task { await page.tag(held, present: false) } } : nil)
        }
        if page.editable {
          TextField("Add tag", text: $tag)
            .font(.figtree(Theme.sizeCaption, .medium))
            .textInputAutocapitalization(.never)
            .autocorrectionDisabled()
            .submitLabel(.done)
            .frame(width: 80)
            .onSubmit {
              let held = tag.trimmingCharacters(in: .whitespaces)
              tag = ""
              if !held.isEmpty { Task { await page.tag(held, present: true) } }
            }
        }
      }
      .animation(.easeOut(duration: Theme.motionQuick), value: page.meta?.tags)
    }
  }

  private func badge(_ icon: Icon, _ text: String, _ ink: Color, _ fill: Color) -> some View {
    Label(text, systemImage: icon.symbol)
      .font(.figtree(Theme.sizeCaption, .medium))
      .foregroundStyle(ink)
      .padding(.horizontal, Theme.spaceSm)
      .frame(height: 24)
      .background(fill, in: Capsule())
  }
}

private struct PageBanner: View {
  let page: PageModel

  var body: some View {
    if let failure = page.saveFailure ?? page.failure {
      ErrorBanner(message: failure) {
        page.failure = nil
        page.title.retry()
        page.body.retry()
      }
    } else if page.row?.trashedAt != nil {
      Text("This page is in Trash.")
        .font(.figtree(Theme.sizeFootnote)).foregroundStyle(Theme.contentSecondary)
    }
  }
}

/// A page's history: its savepoints and every write the deployment refused, newest first; a row
/// opens what it holds and restores it as an ordinary replicated mutation.
private struct HistoryInspector: View {
  let page: PageModel
  @State private var busy = false

  var body: some View {
    NavigationStack {
      Group {
        switch page.revisions?.state ?? .loading {
        case .loading: LoadingState()
        case .failed(let failed):
          EmptyState(icon: .refused, title: "History unavailable", message: failed.message)
        case .ready(let result):
          list(result.page.filter { $0.status == "retained" }.sorted { $0.createdAt > $1.createdAt })
        }
      }
      .background(Theme.backgroundSecondary)
      .navigationTitle("History")
      .navigationBarTitleDisplayMode(.inline)
      .toolbar {
        ToolbarItem(placement: .primaryAction) {
          Button("Savepoint", systemImage: "bookmark") {
            busy = true
            Task {
              await page.savepoint()
              busy = false
            }
          }
          .disabled(busy || !page.space.editable)
        }
      }
      .navigationDestination(for: Revision.self) { RevisionDetail(page: page, revision: $0) }
    }
    .presentationDetents([.medium, .large])
    .presentationDragIndicator(.visible)
    .onAppear(perform: page.openRevisions)
  }

  @ViewBuilder private func list(_ revisions: [Revision]) -> some View {
    if revisions.isEmpty {
      EmptyState(
        icon: .history, title: "No history yet",
        message: "Take a savepoint to come back to. An edit the deployment refuses is kept here too.")
    } else {
      List(revisions) { revision in
        NavigationLink(value: revision) {
          HStack(alignment: .top, spacing: Theme.spaceMd) {
            VStack(alignment: .leading, spacing: Theme.spaceXs) {
              HStack(spacing: Theme.spaceSm) {
                KindBadge(refused: revision.refused)
                Text(relative(revision.createdAt))
                  .font(.figtree(Theme.sizeCaption, .medium)).foregroundStyle(Theme.contentTertiary)
              }
              Text(revision.value?["title"]?.shown ?? "Untitled")
                .font(.figtree(Theme.sizeLabel, .medium)).foregroundStyle(Theme.contentPrimary)
                .lineLimit(1)
              if revision.refused {
                Text(reason(revision))
                  .font(.figtree(Theme.sizeFootnote)).foregroundStyle(Theme.contentSecondary).lineLimit(2)
              }
            }
          }
          .padding(.vertical, Theme.spaceXs)
        }
        .listRowBackground(Theme.backgroundSecondary)
      }
      .listStyle(.plain)
      .scrollContentBackground(.hidden)
    }
  }
}

/// Why a refused revision was refused, in one line.
private func reason(_ revision: Revision) -> String {
  if let code = revision.data?["code"]?.shown { return Revision.explain(code) }
  return revision.code.map(Revision.explain) ?? "The deployment refused this edit."
}

extension Revision {
  static func explain(_ code: String) -> String {
    switch code {
    case "LOCKED": "Someone locked the page before this edit arrived."
    case "MOVED": "Someone moved or changed this block first."
    case "FORBIDDEN": "You no longer have permission to edit here."
    case "NOT_FOUND": "The page or block was deleted first."
    default: code
    }
  }
}

private struct KindBadge: View {
  let refused: Bool

  var body: some View {
    Text(refused ? "Refused" : "Savepoint")
      .font(.figtree(Theme.sizeCaption, .medium))
      .foregroundStyle(refused ? Theme.statusRejected : Theme.contentSecondary)
      .padding(.horizontal, 6)
      .frame(height: 20)
      .background(refused ? Theme.statusBackgroundRejected : Theme.backgroundInset, in: Capsule())
  }
}

private struct RevisionDetail: View {
  let page: PageModel
  let revision: Revision
  @Environment(\.dismiss) private var dismiss
  @State private var busy = false

  var body: some View {
    List {
      Section {
        HStack(spacing: Theme.spaceSm) {
          Text("Viewing \(Date(timeIntervalSince1970: revision.createdAt / 1000).formatted(date: .abbreviated, time: .shortened))")
            .font(.figtree(Theme.sizeFootnote, .medium)).foregroundStyle(Theme.contentSecondary)
          Spacer()
          Button("Restore") {
            busy = true
            Task {
              await page.restore(revision.revId)
              busy = false
              if page.failure == nil { dismiss() }
            }
          }
          .font(.figtree(Theme.sizeFootnote, .semibold))
          .disabled(busy || !page.space.editable)
        }
      }
      .listRowBackground(Theme.backgroundInset)
      Section {
        LabeledContent("Kind") { KindBadge(refused: revision.refused) }
        if let title = revision.value?["title"] { LabeledContent("Title", value: title.shown) }
        if let updated = revision.value?["updatedAt"]?.number {
          LabeledContent("Edited", value: relative(updated))
        }
        if revision.refused { LabeledContent("Why", value: reason(revision)) }
      }
      .font(.figtree(Theme.sizeLabel))
      .listRowBackground(Theme.backgroundSecondary)
      if let failure = page.failure {
        ErrorBanner(message: failure) { page.failure = nil }.listRowBackground(Color.clear)
      }
    }
    .scrollContentBackground(.hidden)
    .background(Theme.backgroundSecondary)
    .navigationTitle(revision.refused ? "Refused edit" : "Savepoint")
    .navigationBarTitleDisplayMode(.inline)
  }
}

/// A page's comments, oldest first, each with its reactions, and a field to add one. In a private
/// space a comment is sealed like the page.
private struct CommentsSheet: View {
  let workspace: Workspace
  let page: PageModel
  @State private var draft = ""

  var body: some View {
    NavigationStack {
      VStack(spacing: 0) {
        content
        HStack(spacing: Theme.spaceSm) {
          TextField("Add a comment", text: $draft, axis: .vertical)
            .font(.figtree(Theme.sizeBody))
            .padding(.horizontal, Theme.spaceMd)
            .padding(.vertical, Theme.spaceSm)
            .background(Theme.backgroundInset, in: RoundedRectangle(cornerRadius: Theme.radiusSmall, style: .continuous))
          Button("Send", systemImage: "arrow.up.circle.fill") {
            let text = draft.trimmingCharacters(in: .whitespacesAndNewlines)
            draft = ""
            if !text.isEmpty { Task { await page.comment(text) } }
          }
          .labelStyle(.iconOnly)
          .font(.system(size: 28))
          .disabled(draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
        }
        .padding(Theme.spaceLg)
      }
      .background(Theme.backgroundSecondary)
      .navigationTitle("Comments")
      .navigationBarTitleDisplayMode(.inline)
    }
    .presentationDetents([.medium, .large])
    .presentationDragIndicator(.visible)
    .onAppear(perform: page.openComments)
  }

  @ViewBuilder private var content: some View {
    if let comments = page.comments {
      if comments.status == .loadingFirstPage {
        if let failed = comments.failed {
          if let kind = SealedState.of(failed, lock: workspace.lock) {
            SealedState(kind: kind).padding(Theme.spaceLg).frame(maxHeight: .infinity, alignment: .top)
          } else {
            EmptyState(icon: .refused, title: "Comments unavailable", message: failed.message)
          }
        } else {
          LoadingState()
        }
      } else if comments.results.isEmpty {
        EmptyState(icon: .comment, title: "No comments yet", message: "Start the conversation about this page.")
      } else {
        List(comments.results) { comment in
          HStack(alignment: .top, spacing: Theme.spaceMd) {
            Avatar(name: comment.name)
            VStack(alignment: .leading, spacing: Theme.spaceXs) {
              HStack {
                Text(comment.name).font(.figtree(Theme.sizeLabel, .semibold))
                Text(relative(comment._creationTime))
                  .font(.figtree(Theme.sizeCaption, .medium)).foregroundStyle(Theme.contentTertiary)
              }
              Text(comment.text).font(.figtree(Theme.sizeBody)).foregroundStyle(Theme.contentPrimary)
              Button {
                Task { await page.react(comment.id) }
              } label: {
                Label("\(Int(comment.reactions))", systemImage: "hand.thumbsup")
                  .font(.figtree(Theme.sizeCaption, .medium))
                  .foregroundStyle(Theme.contentSecondary)
                  .padding(.horizontal, Theme.spaceSm)
                  .frame(height: 24)
                  .background(Theme.backgroundInset, in: Capsule())
              }
              .buttonStyle(.plain)
              .sensoryFeedback(.increase, trigger: comment.reactions)
            }
          }
          .listRowBackground(Theme.backgroundSecondary)
          .swipeActions {
            if comment.name.lowercased() == workspace.name.lowercased() || page.space.role == .owner {
              Button("Delete", systemImage: Icon.trash.symbol, role: .destructive) {
                Task { await page.uncomment(comment.id) }
              }
            }
          }
        }
        .listStyle(.plain)
        .scrollContentBackground(.hidden)
      }
    } else {
      LoadingState()
    }
  }
}
