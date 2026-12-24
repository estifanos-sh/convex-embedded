import ConvexEmbedded
import SwiftUI

/// One page (arch/demo-workspace.md §8.2): writing fills the screen. One line above the title says
/// when the page was last edited; share, history, Trash and the rest sit in the bar. History is the
/// inspector beside it on a wide screen and a sheet on a phone.
/// Each part reads only the state it shows, so a keystroke renders the field it changed.
struct PageScreen: View {
  let app: AppModel
  let workspace: Workspace
  @Bindable var page: PageModel
  @Environment(\.horizontalSizeClass) private var size

  var body: some View {
    let wide = size == .regular
    ZStack {
      Theme.backgroundSecondary.ignoresSafeArea()
      if let kind = SealedState.of(page, lock: workspace.lock) {
        VStack(alignment: .leading, spacing: Theme.spaceLg) {
          SealedState(kind: kind)
          if kind == .locked {
            Button("Add this \(Device.model)") { workspace.push(.devices) }.buttonStyle(Ink(compact: true))
          }
          Spacer()
        }
        .padding(Theme.spaceXl)
      } else if let failed = page.unavailable {
        EmptyState(title: "This page can't be opened", message: failed.message, detail: failed.detail, action: ("Try again", page.reopen))
      } else if page.loaded {
        canvas(wide: wide).transition(.opacity)
      } else {
        LoadingState()
      }
    }
    .animation(.easeOut(duration: Theme.motionStandard), value: page.loaded)
    .onAppear { page.show() }
    .onDisappear { page.hide() }
    .navigationTitle("")
    .navigationBarTitleDisplayMode(.inline)
    // After the inspector, so the bar belongs to the page's column and not to the inspector's content.
    .modifier(HistoryPanel(page: page, wide: wide))
    .toolbar {
      ToolbarItemGroup(placement: .topBarTrailing) { PageActions(workspace: workspace, page: page) }
      if let count = page.selection.count {
        SelectionBar(selection: page.selection, count: count)
      }
    }
    .sheet(item: $page.sheet) { sheet in
      switch sheet {
      case .comments: CommentsSheet(workspace: workspace, page: page)
      case .icon: IconSheet(page: page)
      case .tags: TagsSheet(page: page)
      }
    }
  }

  private func canvas(wide: Bool) -> some View {
    let inset = wide ? Theme.spaceXxxl - Theme.spaceLg : Theme.spaceXs
    return BlockEditor(app: app, workspace: workspace, page: page)
      .padding(.horizontal, inset)
      .frame(maxWidth: Theme.layoutColumn + (wide ? 2 * Theme.spaceXxxl : 0))
      .frame(maxWidth: .infinity)
  }
}

struct PageHeader: View {
  let app: AppModel
  let workspace: Workspace
  let page: PageModel
  let lead: Lead

  var body: some View {
    VStack(alignment: .leading, spacing: Theme.spaceXs) {
      PageNotice(workspace: workspace, page: page)
      TogetherLine(connection: app.connection, together: page.together)
      Meta(page: page)
      if let icon = page.head?.icon, !icon.isEmpty { Text(icon).font(.title) }
      LeadField(page: page, lead: lead)
    }
    .padding(.horizontal, Theme.spaceLg)
    .padding(.vertical, Theme.spaceXs)
    .frame(maxWidth: .infinity, alignment: .leading)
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
        HistorySheet(page: page)
          .inspectorColumnWidth(Theme.layoutInspector)
      }
    } else {
      content.sheet(isPresented: $page.history) {
        HistorySheet(page: page)
      }
    }
  }
}

/// When the page was last edited and by whom, its tags, and whether it is locked, in one quiet
/// line each: "Edited now by Ada" as a co-member's write arrives, online or linked directly.
private struct Meta: View {
  let page: PageModel

  var body: some View {
    VStack(alignment: .leading, spacing: 2) {
      if let head = page.head, let last = page.edited.value ?? nil {
        let at = relative(last.at)
        let by = last.by.map { " by \($0)" } ?? ""
        Text(head.trashed ? "In Trash, edited \(at)\(by)" : "Edited \(at)\(by)")
      }
      if page.locked {
        Text("Locked. Unlock it from the menu to edit.")
      }
      if !page.tags.isEmpty {
        Text("Tagged \(page.tags.sorted().formatted(.list(type: .and)))")
      }
    }
    .font(.footnote)
    .foregroundStyle(Theme.contentSecondary)
  }
}

/// What needs the person on this page: an edit of it that wasn't saved, or a failure.
private struct PageNotice: View {
  let workspace: Workspace
  let page: PageModel

  var body: some View {
    if let refusal = page.refusal {
      box {
        VStack(alignment: .leading, spacing: Theme.spaceSm) {
          Notice(
            title: "Your edit wasn't saved", detail: refusal.line, unread: true, code: refusal.unexplained,
            open: { page.history = true })
          if let kept = refusal.kept {
            Text(kept).font(.body).foregroundStyle(Theme.contentPrimary).textSelection(.enabled)
          }
          HStack(spacing: Theme.spaceMd) {
            if let kept = refusal.kept {
              Button("Copy") { UIPasteboard.general.string = kept }
            }
            Button("Dismiss") { Task { await workspace.dismiss(refusal) } }
          }
          .font(.subheadline)
        }
      }
    } else if let failure = page.saveFailure ?? page.failure {
      box {
        FailureRow(failure: failure) {
          page.failure = nil
          page.title.retry()
          page.body.retry()
        }
      }
    }
  }

  private func box(_ content: () -> some View) -> some View {
    content()
      .padding(Theme.spaceMd)
      .background(Theme.backgroundPrimary, in: RoundedRectangle(cornerRadius: Theme.cornerGroup, style: .continuous))
      .padding(.bottom, Theme.spaceSm)
  }
}

/// Share and History in the bar, the page's own actions under `…`: Favorite, Comments, Icon…,
/// Tags…, Lock, then Move to Trash last, which asks first, says why where this account can't trash
/// the page, and restores a page already in Trash.
private struct PageActions: View {
  let workspace: Workspace
  let page: PageModel
  @State private var trash = Trash.idle

  /// What Move to Trash shows: nothing, its confirmation, or why this account can't.
  private enum Trash: Equatable {
    case idle
    case asked
    case refused(String)
  }

  var body: some View {
    let favorite = workspace.pinned.contains(page.id)
    Button("Share", systemImage: "square.and.arrow.up") { workspace.sheet = .share(page.space.id) }
    Button("History", systemImage: Icon.history.symbol) { page.history.toggle() }
      .keyboardShortcut("h", modifiers: [.command, .shift])
    Menu("More", systemImage: Icon.more.symbol) {
      Button(
        favorite ? "Remove from Favorites" : "Add to Favorites",
        systemImage: favorite ? Icon.favorited.symbol : Icon.favorite.symbol
      ) {
        Task { await workspace.toggleFavorite(page.id) }
      }
      Button("Comments", systemImage: Icon.comment.symbol) { page.sheet = .comments }
      if page.writable {
        Button("Icon…", systemImage: Icon.reaction.symbol) { page.sheet = .icon }
        Button("Tags…", systemImage: Icon.tag.symbol) { page.sheet = .tags }
      }
      if page.space.writable {
        Button(page.locked ? "Unlock" : "Lock", systemImage: page.locked ? "lock.open" : Icon.locked.symbol) {
          Task { await page.lock(!page.locked) }
        }
        .keyboardShortcut("l", modifiers: [.command, .shift])
      }
      Divider()
      if page.head?.trashed == true {
        Button("Restore", systemImage: Icon.restore.symbol) { Task { await workspace.restore(page.id) } }
          .disabled(!page.space.writable)
      } else {
        Button("Move to Trash", systemImage: Icon.trash.symbol, role: .destructive) {
          trash = page.space.trashRefusal(page.id).map(Trash.refused) ?? .asked
        }
      }
    }
    .disabled(page.head == nil)
    .confirmationDialog(
      "Move this page to Trash?", isPresented: Binding(get: { trash == .asked }, set: { if !$0 { trash = .idle } }),
      titleVisibility: .visible
    ) {
      Button("Move to Trash", role: .destructive) { Task { await workspace.trash(page.id) } }
    } message: {
      Text("It stays in Trash for 30 days with the pages inside it, until you restore it or delete it for good.")
    }
    .alert(
      "This page can't go to Trash",
      isPresented: Binding(
        get: { if case .refused = trash { true } else { false } }, set: { if !$0 { trash = .idle } })
    ) {
      Button("OK", role: .cancel) {}
    } message: {
      if case .refused(let why) = trash { Text(why) }
    }
  }
}

/// The page's icon: a grid of emoji, the chosen one marked, and Remove once it has one.
private struct IconSheet: View {
  let page: PageModel
  @Environment(\.dismiss) private var dismiss

  private static let icons = [
    "📄", "📝", "📌", "💡", "🚀", "📚", "✅", "🗂️", "🎯", "🧭", "🌱", "🏠",
    "🛠️", "🎨", "📈", "🧪", "✈️", "🍳", "🔖", "⭐️",
  ]

  var body: some View {
    let current = page.head?.icon
    NavigationStack {
      ScrollView {
        LazyVGrid(columns: [GridItem(.adaptive(minimum: 56), spacing: Theme.spaceSm)], spacing: Theme.spaceSm) {
          ForEach(Self.icons, id: \.self) { choice in
            Button {
              Task { await page.icon(choice) }
              dismiss()
            } label: {
              Text(choice)
                .font(.largeTitle)
                .frame(width: 56, height: 56)
                .background(
                  choice == current ? Theme.backgroundTertiary : .clear,
                  in: RoundedRectangle(cornerRadius: Theme.cornerField, style: .continuous))
            }
            .buttonStyle(.plain)
            .accessibilityAddTraits(choice == current ? .isSelected : [])
          }
        }
        .padding(Theme.spaceLg)
      }
      .navigationTitle("Icon")
      .navigationBarTitleDisplayMode(.inline)
      .toolbar {
        if current?.isEmpty == false {
          ToolbarItem(placement: .topBarLeading) {
            Button("Remove", role: .destructive) {
              Task { await page.icon(nil) }
              dismiss()
            }
          }
        }
        ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } }
      }
    }
    .presentationDetents([.medium, .large])
  }
}

/// The page's tags as a list, each removed by a swipe, and a field at its end that adds one and
/// stays focused for the next, as Reminders edits tags; a tag the server turned down says why here.
private struct TagsSheet: View {
  let page: PageModel
  @Environment(\.dismiss) private var dismiss
  @State private var draft = ""
  @FocusState private var adding: Bool

  var body: some View {
    NavigationStack {
      List {
        Section {
          ForEach(page.tags.sorted(), id: \.self) { held in
            Label(held, systemImage: Icon.tag.symbol)
              .swipeActions {
                Button("Remove", systemImage: Icon.trash.symbol) {
                  Task { await page.tag(held, present: false) }
                }
                .labelStyle(.iconOnly)
                .tint(.red)
              }
          }
          TextField("Add a tag", text: $draft)
            .textInputAutocapitalization(.never)
            .autocorrectionDisabled()
            .submitLabel(.done)
            .focused($adding)
            .onSubmit {
              let held = draft.trimmingCharacters(in: .whitespaces)
              draft = ""
              if !held.isEmpty {
                Task { await page.tag(held, present: true) }
                adding = true
              }
            }
        }
        if let failure = page.failure {
          Section { FailureRow(failure: failure) { page.failure = nil } }
        }
      }
      .grouped()
      .navigationTitle("Tags")
      .navigationBarTitleDisplayMode(.inline)
      .toolbar {
        ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } }
      }
    }
    .presentationDetents([.medium, .large])
  }
}

/// A page's history: its saved versions and every edit that couldn't be saved, oldest to newest
/// along a strip. The version picked shows above the strip with the one thing it can do; restoring
/// is an ordinary replicated mutation.
private struct HistorySheet: View {
  let page: PageModel
  @Environment(\.dismiss) private var dismiss
  @State private var picked: String?
  /// The save or restore with the client, until it answers.
  @State private var writing: Task<Void, Never>?

  private var busy: Bool { writing != nil }

  var body: some View {
    NavigationStack {
      Group {
        switch page.revisions?.state ?? .unloaded {
        case .unloaded: LoadingState()
        case .failed(let failed):
          EmptyState(title: "History can't be shown", message: failed.message, detail: failed.detail)
        case .ready(let result):
          content(result.page.filter { $0.status == "retained" }.sorted { $0.createdAt < $1.createdAt })
        }
      }
      .background(Theme.backgroundSecondary)
      .navigationTitle("History")
      .navigationBarTitleDisplayMode(.inline)
      .toolbar {
        ToolbarItem(placement: .topBarLeading) {
          Button("Save version") { save() }.disabled(busy || !page.space.editable)
        }
        ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } }
      }
    }
    .presentationDetents([.large])
  }

  @ViewBuilder private func content(_ revisions: [Revision]) -> some View {
    if revisions.isEmpty, page.refused?.status == .loadingFirstPage {
      LoadingState()
    } else if revisions.isEmpty, let refused = page.refused, !refused.results.isEmpty {
      ScrollView { RefusedEdits(pages: refused) }
    } else if revisions.isEmpty {
      EmptyState(
        title: "No versions yet",
        message: "Save a version to come back to it. An edit that couldn't be saved is kept here too.",
        action: page.space.editable ? ("Save this version", { save() }) : nil)
    } else {
      let shown = revisions.first { $0.revId == picked } ?? revisions[revisions.count - 1]
      ScrollView {
        VStack(alignment: .leading, spacing: Theme.spaceSm) {
          Text(shown.value?["title"]?.shown.nilIfBlank ?? "Untitled")
            .font(.title.bold()).foregroundStyle(Theme.contentPrimary)
          Text(shown.deleted ? "Deleted \(when(shown.createdAt))" : "As it was \(when(shown.createdAt))")
            .font(.footnote).foregroundStyle(Theme.contentSecondary)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(Theme.spaceXl)
        if previewed(shown) {
          Kept(page: page, revision: shown.revId).id(shown.revId)
        }
        if let refused = page.refused { RefusedEdits(pages: refused) }
      }
      .safeAreaBar(edge: .bottom) {
        Card(revision: shown, revisions: revisions, busy: busy, editable: page.space.editable, picked: $picked) {
          writing = Task {
            await page.restore(shown.revId)
            writing = nil
            if page.failure == nil { dismiss() }
          }
        }
      }
    }
  }

  /// A shared page's savepoint shows its body; a sealed one's blocks open only in the page itself
  /// (docs/spec/fields/sealed.yaml, Bound).
  private func previewed(_ revision: Revision) -> Bool {
    !revision.refused && !revision.deleted && page.space.kind == .shared
  }

  private func save() {
    writing = Task {
      await page.savepoint()
      writing = nil
    }
  }
}

/// Every edit of the page and its blocks the deployment refused, dismissed or not: when, why, and the
/// text it kept, to copy.
private struct RefusedEdits: View {
  let pages: Pages<Unsaved>

  var body: some View {
    LazyVStack(alignment: .leading, spacing: Theme.spaceLg) {
      ForEach(pages.results) { refusal in
        VStack(alignment: .leading, spacing: 2) {
          Text(refusal.title).font(.body.weight(.semibold)).foregroundStyle(Theme.contentPrimary)
          Text("From \(when(refusal.createdAt)). \(refusal.why)")
            .font(.subheadline).foregroundStyle(Theme.contentSecondary)
          if let kept = refusal.kept {
            Text(kept).font(.body).foregroundStyle(Theme.contentPrimary).textSelection(.enabled)
            Button("Copy") { UIPasteboard.general.string = kept }
          }
          if let code = refusal.unexplained { Details(code: code) }
        }
      }
      if pages.status == .canLoadMore {
        Button("Show earlier edits") { pages.loadMore() }
      }
    }
    .frame(maxWidth: .infinity, alignment: .leading)
    .padding(Theme.spaceXl)
  }
}

/// What a savepoint kept of the page's body, set as the editor sets it, to read before restoring.
private struct Kept: View {
  let page: PageModel
  let revision: String
  @State private var blocks: Live<[SavedBlock]>?

  var body: some View {
    preview.task { blocks = page.preview(revision) }
  }

  @ViewBuilder private var preview: some View {
    switch blocks?.state ?? .unloaded {
    case .unloaded: ProgressView().frame(maxWidth: .infinity).padding(Theme.spaceXl)
    case .failed(let failed): Text(failed.message).font(.footnote).foregroundStyle(Theme.contentSecondary).padding(.horizontal, Theme.spaceXl)
    case .ready(let kept):
      let numbers = Self.numbered(kept)
      VStack(alignment: .leading, spacing: Theme.spaceSm) {
        ForEach(Array(kept.enumerated()), id: \.element.id) { at, block in
          HStack(alignment: .firstTextBaseline, spacing: Theme.spaceSm) {
            if let marker = Self.marker(block, numbers[at]) {
              Text(marker).foregroundStyle(Theme.contentSecondary).monospacedDigit()
            }
            Text(AttributedString(Typeset.attributed(block.content, block.type, block.props)))
          }
          .padding(.leading, CGFloat(block.depth) * Theme.layoutIndent)
        }
      }
      .frame(maxWidth: .infinity, alignment: .leading)
      .padding(.horizontal, Theme.spaceXl)
      .padding(.bottom, Theme.spaceXl)
    }
  }

  private static func marker(_ block: SavedBlock, _ number: Int) -> String? {
    switch block.type {
    case "bulletListItem": "•"
    case "numberedListItem": "\(number)."
    case "checkListItem": block.props["checked"] == .bool(true) ? "☑︎" : "☐"
    default: nil
    }
  }

  /// Each block's place in its numbered list, counted as the editor counts a run at one depth.
  private static func numbered(_ blocks: [SavedBlock]) -> [Int] {
    var counts: [Int] = []
    return blocks.map { block in
      let depth = Int(block.depth)
      counts = Array(counts.prefix(depth + 1)) + Array(repeating: 0, count: max(0, depth + 1 - counts.count))
      counts[depth] = block.type == "numberedListItem" ? counts[depth] + 1 : 0
      return counts[depth]
    }
  }
}

/// The picked version: what it is, the strip to move along, and its one action.
private struct Card: View {
  let revision: Revision
  let revisions: [Revision]
  let busy: Bool
  let editable: Bool
  @Binding var picked: String?
  let restore: () -> Void

  var body: some View {
    VStack(alignment: .leading, spacing: Theme.spaceMd) {
      VStack(alignment: .leading, spacing: 2) {
        Text(revision.refused || revision.replaced ? "Your edit from \(when(revision.createdAt))" : "Saved \(when(revision.createdAt))")
          .font(.body.weight(.semibold)).foregroundStyle(Theme.contentPrimary)
        Text(
          revision.refused
            ? "Not saved. \(revision.why)"
            : revision.replaced
              ? "Saved, but not as you typed it, since the page had changed."
              : "Restoring puts back its title and every block it saved.")
          .font(.subheadline).foregroundStyle(revision.refused ? Theme.contentError : Theme.contentSecondary)
        if revision.refused, let code = revision.unexplained { Details(code: code) }
      }
      Strip(revisions: revisions, picked: revision.revId) { picked = $0 }
      Button(action: restore) {
        if busy { ProgressView().tint(Theme.contentOnAccent) } else { Text(revision.refused ? "Try this edit again" : "Restore this version") }
      }
      .buttonStyle(Ink())
      .disabled(busy || !editable)
    }
    .padding(.horizontal, Theme.spaceXl)
    .padding(.vertical, Theme.spaceLg)
  }
}

/// One tick a version, oldest at the left; the picked one stands taller in a capsule. A tap or a
/// drag along it picks the version under the finger, with a tick of the haptic engine.
private struct Strip: View {
  let revisions: [Revision]
  let picked: String
  let pick: (String) -> Void

  var body: some View {
    VStack(spacing: Theme.spaceXs) {
      GeometryReader { frame in
        let step = revisions.count > 1 ? frame.size.width / CGFloat(revisions.count - 1) : 0
        ZStack(alignment: .leading) {
          ForEach(Array(revisions.enumerated()), id: \.element.revId) { index, revision in
            let chosen = revision.revId == picked
            Capsule()
              .fill(chosen ? Theme.contentPrimary : revision.refused ? Theme.contentSecondary : Theme.lineEmphasis)
              .frame(width: chosen ? 6 : 2, height: chosen ? 26 : revision.refused ? 18 : 12)
              .overlay {
                if chosen { Capsule().stroke(Theme.contentPrimary, lineWidth: 2).frame(width: 12, height: 32) }
              }
              .position(x: revisions.count > 1 ? CGFloat(index) * step : frame.size.width / 2, y: frame.size.height / 2)
          }
        }
        .contentShape(.rect)
        .gesture(
          DragGesture(minimumDistance: 0).onChanged { drag in
            let index = step > 0 ? Int((drag.location.x / step).rounded()) : 0
            let at = revisions[max(0, min(revisions.count - 1, index))].revId
            if at != picked { pick(at) }
          })
      }
      .frame(height: 34)
      .padding(.horizontal, 6)
      HStack {
        Text(Self.day(revisions.first?.createdAt ?? 0))
        Spacer()
        Text(revisions.count > 1 ? Self.day(revisions.last?.createdAt ?? 0) : "")
      }
      .font(.caption).foregroundStyle(Theme.contentSecondary)
    }
    .sensoryFeedback(.selection, trigger: picked)
    .accessibilityElement()
    .accessibilityLabel("Versions")
    .accessibilityValue(when(revisions.first { $0.revId == picked }?.createdAt ?? 0))
    .accessibilityAdjustableAction { direction in
      guard let at = revisions.firstIndex(where: { $0.revId == picked }) else { return }
      let next = direction == .increment ? min(at + 1, revisions.count - 1) : max(at - 1, 0)
      pick(revisions[next].revId)
    }
  }

  private static func day(_ ms: Double) -> String {
    let date = Date(timeIntervalSince1970: ms / 1000)
    if Calendar.current.isDateInToday(date) { return date.formatted(date: .omitted, time: .shortened) }
    if Calendar.current.isDateInYesterday(date) { return "Yesterday" }
    return date.formatted(.dateTime.weekday(.wide))
  }
}

extension String {
  var nilIfBlank: String? { trimmingCharacters(in: .whitespaces).isEmpty ? nil : self }
}

extension Revision {
  /// Why the deployment refused this write, in one plain sentence: the handler's own code where it
  /// threw one, else the refusal's (demos/notes/lib/refused.ts).
  var why: String { Self.explain(data?["code"]?.shown ?? code) }

  /// The code a refused write shows under Details: its own, where `Sentences.refused` has no
  /// sentence for it (demos/notes/lib/refused.ts, unexplained).
  var unexplained: String? {
    let named = data?["code"]?.shown ?? code
    return named.flatMap { Sentences.refused[$0] } == nil ? (named ?? "No code") : nil
  }

  /// The sentence for a refusal's code, the handler's own or Embedded's (demos/notes/lib/sentences.ts).
  static func explain(_ code: String?) -> String {
    code.flatMap { Sentences.refused[$0] } ?? Sentences.refusedOther
  }
}

/// The field a comment is typed in, opened with this device's unsent draft of the page and keeping
/// each change as it (`local/comments`), so a relaunch shows what was typed, offline too.
private struct CommentComposer: View {
  let page: PageModel
  @State private var draft: String

  init(page: PageModel, kept: String) {
    self.page = page
    _draft = State(initialValue: kept)
  }

  private var empty: Bool { draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }

  var body: some View {
    HStack(alignment: .bottom, spacing: Theme.spaceSm) {
      TextField("Add a comment", text: $draft, axis: .vertical)
        .padding(.horizontal, Theme.spaceLg)
        .padding(.vertical, Theme.spaceMd)
        .background(Theme.backgroundSecondary, in: RoundedRectangle(cornerRadius: Theme.cornerField, style: .continuous))
        .onChange(of: draft) { _, body in page.keep(body) }
      Button("Send", systemImage: "arrow.up") {
        let text = draft.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { return }
        draft = ""
        Task { if !(await page.comment(text)) { draft = text } }
      }
      .labelStyle(.iconOnly)
      .font(.body.weight(.semibold))
      .frame(width: 44, height: 44)
      .background(empty ? Theme.backgroundTertiary : Theme.accentBase, in: Circle())
      .foregroundStyle(empty ? Theme.contentTertiary : Theme.contentOnAccent)
      .disabled(empty)
    }
    .padding(Theme.spaceMd)
  }
}

/// A page's comments, oldest first, each with its reactions, and a field to add one. In a private
/// space a comment is sealed like the page.
private struct CommentsSheet: View {
  let workspace: Workspace
  let page: PageModel

  var body: some View {
    NavigationStack {
      content
        .safeAreaInset(edge: .bottom) {
          if workspace.lock != .locked, case .ready(let kept)? = page.draft?.state { CommentComposer(page: page, kept: kept) }
        }
        .background(Theme.backgroundPrimary)
        .navigationTitle("Comments")
        .navigationBarTitleDisplayMode(.inline)
    }
    .presentationDetents([.medium, .large])
    .presentationDragIndicator(.visible)
  }

  @ViewBuilder private var content: some View {
    if let comments = page.comments {
      let rows = comments.results
      if comments.status == .loadingFirstPage {
        if let failed = comments.failed {
          if let kind = SealedState.of(failed, lock: workspace.lock) {
            SealedState(kind: kind).padding(Theme.spaceXl).frame(maxHeight: .infinity, alignment: .top)
          } else {
            EmptyState(title: "Comments can't be shown", message: failed.message, detail: failed.detail)
          }
        } else {
          LoadingState()
        }
      } else if rows.isEmpty, comments.status == .exhausted {
        EmptyState(title: "No comments yet", message: "Say something about this page. Everyone in the space sees it.")
      } else {
        List {
          ForEach(rows) { comment in
          HStack(alignment: .top, spacing: Theme.spaceMd) {
            PersonMark(user: comment.author, name: comment.name, size: 28)
            VStack(alignment: .leading, spacing: 2) {
              HStack(alignment: .firstTextBaseline) {
                Text(comment.name).font(.subheadline.weight(.semibold)).foregroundStyle(Theme.contentPrimary)
                Text(relative(comment._creationTime)).font(.footnote).foregroundStyle(Theme.contentSecondary)
              }
              Text(comment.text).foregroundStyle(Theme.contentPrimary)
              Button {
                Task { await page.react(comment.id) }
              } label: {
                Label(comment.reactions == 0 ? "Thank" : "\(Int(comment.reactions))", systemImage: "hand.thumbsup")
                  .font(.footnote).foregroundStyle(Theme.contentSecondary)
              }
              .buttonStyle(.borderless)
              .padding(.top, 2)
              .sensoryFeedback(.increase, trigger: comment.reactions)
            }
          }
          .padding(.vertical, 2)
          .swipeActions {
            if comment.name.lowercased() == workspace.name.lowercased() || page.space.role == .owner {
              Button("Delete", systemImage: Icon.trash.symbol) {
                Task { await page.uncomment(comment.id) }
              }
              .labelStyle(.iconOnly)
              .tint(.red)
            }
          }
          }
          Further(comments)
        }
        .grouped()
      }
    } else {
      LoadingState()
    }
  }
}
