import SwiftUI

/// The documents list: the pinned documents, then every document a page at a time, newest first;
/// a search of the titles; a button that creates a document and opens it.
struct NotesScreen: View {
  @Bindable var app: AppModel

  var body: some View {
    NavigationStack(path: $app.path) {
      ZStack {
        Theme.background.ignoresSafeArea()
        content
      }
      .navigationTitle("Notes")
      .toolbarBackground(Theme.background, for: .navigationBar)
      .toolbar {
        ToolbarItem(placement: .topBarTrailing) {
          StatusPill(link: app.connection.link, saving: false, failure: nil)
        }
      }
      .modifier(BottomBar(create: CreateButton(creating: app.creating) { Task { await app.create() } }))
      .searchable(text: $app.search, prompt: "Search documents")
      .onChange(of: app.search) { app.searchChanged() }
      .onChange(of: app.path) { app.pathChanged() }
      .navigationDestination(for: String.self) { id in
        NoteScreen(note: app.note(id), app: app)
      }
    }
  }

  @ViewBuilder private var content: some View {
    let pages = app.found ?? app.list
    if pages.status == .loadingFirstPage {
      if let failure = pages.failure {
        Placeholder(title: "Couldn’t open documents", message: failure, error: true)
      } else {
        VStack(spacing: 12) {
          ProgressView().tint(Theme.accent)
          Text(app.found == nil ? "Opening the embedded store…" : "Searching…")
            .font(.system(size: 15)).foregroundStyle(Theme.secondary)
        }
      }
    } else if app.rows.isEmpty {
      if app.found != nil {
        Placeholder(title: "No matching documents", message: "Try a different title.")
      } else {
        Placeholder(
          title: "Your workspace is ready",
          message: "Create a document. Changes are stored instantly and remain available offline.",
          action: ("Create document", { Task { await app.create() } }))
      }
    } else {
      DocumentList(app: app, pages: pages)
    }
  }
}

private struct DocumentList: View {
  let app: AppModel
  let pages: Pages<Summary>

  var body: some View {
    let pinned = app.pinnedIds
    let rows = app.rows
    List {
      if let failure = app.failure {
        Banner(message: failure) { app.failure = nil }
          .listRowInsets(EdgeInsets(top: 4, leading: 12, bottom: 4, trailing: 12))
          .listRowBackground(Color.clear)
          .listRowSeparator(.hidden)
      }
      PerfReadout(perf: app.perf, kinds: [.list, .search, .update])
        .listRowInsets(EdgeInsets(top: 0, leading: 16, bottom: 4, trailing: 16))
        .listRowBackground(Color.clear)
        .listRowSeparator(.hidden)
      if !pinned.isEmpty, app.found == nil {
        Label("\(pinned.count) pinned on this device", systemImage: "pin.fill")
          .font(.system(size: 12)).foregroundStyle(Theme.tertiary)
          .listRowBackground(Color.clear)
          .listRowSeparator(.hidden)
      }
      ForEach(rows) { document in
        DocumentRow(document: document, pinned: pinned.contains(document.id)) {
          app.open(document.id)
        } pin: {
          Task { await app.togglePin(document.id) }
        }
        .listRowInsets(EdgeInsets(top: 4, leading: 12, bottom: 4, trailing: 12))
        .listRowBackground(Color.clear)
        .listRowSeparator(.hidden)
        .swipeActions(edge: .trailing) {
          Button("Delete", systemImage: "trash", role: .destructive) {
            Task { await app.delete(document.id) }
          }
        }
        .swipeActions(edge: .leading) {
          Button(
            pinned.contains(document.id) ? "Unpin" : "Pin",
            systemImage: pinned.contains(document.id) ? "pin.slash" : "pin"
          ) {
            Task { await app.togglePin(document.id) }
          }
          .tint(Theme.accent)
        }
        .onAppear {
          if document.id == rows.last?.id { pages.loadMore() }
        }
      }
      if pages.status == .loadingMore {
        ProgressView().tint(Theme.accent)
          .frame(maxWidth: .infinity)
          .listRowBackground(Color.clear)
          .listRowSeparator(.hidden)
      }
      Color.clear.frame(height: 72)
        .listRowBackground(Color.clear)
        .listRowSeparator(.hidden)
    }
    .listStyle(.plain)
    .scrollContentBackground(.hidden)
    .scrollDismissesKeyboard(.immediately)
  }
}

private struct DocumentRow: View {
  let document: Summary
  let pinned: Bool
  let open: () -> Void
  let pin: () -> Void

  var body: some View {
    HStack(spacing: 12) {
      Button(action: open) {
        HStack(spacing: 12) {
          Image(systemName: "doc.text")
            .font(.system(size: 17)).foregroundStyle(Theme.tertiary)
          VStack(alignment: .leading, spacing: 4) {
            Text(document.title.isEmpty ? "Untitled" : document.title)
              .font(.system(size: 15, weight: .semibold)).foregroundStyle(Theme.primary)
              .lineLimit(1)
            Text(Date(timeIntervalSince1970: document.updatedAt / 1000), format: Self.updated)
              .font(.system(size: 12)).foregroundStyle(Theme.tertiary)
          }
          Spacer(minLength: 0)
        }
        .contentShape(Rectangle())
      }
      .buttonStyle(.plain)
      .accessibilityHint("Opens this document")
      Button(action: pin) {
        Image(systemName: pinned ? "star.fill" : "star")
          .font(.system(size: 16))
          .foregroundStyle(pinned ? Theme.primary : Theme.tertiary)
          .frame(width: 32, height: 32)
      }
      .buttonStyle(.borderless)
      .accessibilityLabel(pinned ? "Unpin document" : "Pin document")
      Image(systemName: "chevron.right")
        .font(.system(size: 13, weight: .semibold)).foregroundStyle(Theme.tertiary)
    }
    .padding(.horizontal, 12)
    .frame(minHeight: 62)
    .background(Theme.surface, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
    .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).stroke(Theme.border))
  }

  private static let updated = Date.FormatStyle().month(.abbreviated).day().hour().minute()
}

/// The search field and the create button in the bottom toolbar, as iOS 26's Notes places them;
/// earlier systems keep search under the title and the button at the toolbar's end.
private struct BottomBar: ViewModifier {
  let create: CreateButton

  func body(content: Content) -> some View {
    if #available(iOS 26.0, *) {
      content.toolbar {
        DefaultToolbarItem(kind: .search, placement: .bottomBar)
        ToolbarSpacer(.fixed, placement: .bottomBar)
        ToolbarItem(placement: .bottomBar) { create }
      }
    } else {
      content.toolbar {
        ToolbarItem(placement: .bottomBar) { Spacer() }
        ToolbarItem(placement: .bottomBar) { create }
      }
    }
  }
}

private struct CreateButton: View {
  let creating: Bool
  let create: () -> Void

  var body: some View {
    Button(action: create) {
      if creating {
        ProgressView()
      } else {
        Image(systemName: "square.and.pencil")
      }
    }
    .disabled(creating)
    .accessibilityLabel("Create document")
    .sensoryFeedback(.impact(weight: .light), trigger: creating) { _, now in now }
  }
}

/// Where the document's writes and the device's link to the deployment stand, as the Expo demo
/// tells it (`demos/notes/native/src/status.ts`).
struct StatusPill: View {
  let link: Connection.Link
  let saving: Bool
  let failure: String?
  var retry: (() -> Void)?

  var body: some View {
    let (label, tone, emphasized) = state
    Button {
      retry?()
    } label: {
      HStack(spacing: 7) {
        Circle().fill(tone).frame(width: 7, height: 7)
        Text(label).font(.system(size: 12, weight: .semibold)).foregroundStyle(Theme.secondary)
      }
      .padding(.horizontal, emphasized ? 10 : 4)
      .frame(minHeight: 28)
      .background(emphasized ? Theme.raised : .clear, in: Capsule())
      .fixedSize()
    }
    .buttonStyle(.plain)
    .disabled(failure == nil)
    .accessibilityLabel(failure.map { "\(label): \($0)" } ?? label)
  }

  private var state: (String, Color, Bool) {
    if failure != nil { return ("Retry", Theme.errorText, true) }
    if saving { return ("Saving", Theme.progress, true) }
    switch link {
    case .online: return ("Synced", Theme.success, false)
    case .offline: return ("Saved offline", Theme.warning, true)
    case .starting: return ("Connecting", Theme.progress, true)
    }
  }
}

struct Banner: View {
  let message: String
  let dismiss: () -> Void

  var body: some View {
    HStack(alignment: .top, spacing: 8) {
      Image(systemName: "exclamationmark.triangle.fill")
      Text(message).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
      Button("Dismiss", systemImage: "xmark", action: dismiss).labelStyle(.iconOnly)
    }
    .font(.system(size: 13))
    .foregroundStyle(Theme.errorText)
    .padding(12)
    .background(Theme.errorBackground, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
  }
}

struct Placeholder: View {
  let title: String
  let message: String
  var error = false
  var action: (String, () -> Void)?

  var body: some View {
    VStack(spacing: 12) {
      Text(title)
        .font(.system(size: 18, weight: .bold)).foregroundStyle(Theme.primary)
      Text(message)
        .font(.system(size: 15)).foregroundStyle(error ? Theme.errorText : Theme.secondary)
        .textSelection(.enabled)
      if let (label, run) = action {
        Button(label, action: run)
          .font(.system(size: 15, weight: .bold))
          .foregroundStyle(.white)
          .padding(.horizontal, 20)
          .frame(minHeight: 46)
          .background(Theme.accent, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
          .padding(.top, 8)
      }
    }
    .multilineTextAlignment(.center)
    .frame(maxWidth: 340)
    .padding(24)
    .frame(maxWidth: .infinity, maxHeight: .infinity)
  }
}

/// The local store's latencies: for each kind, the last span measured and the median so far.
struct PerfReadout: View {
  let perf: Perf
  let kinds: [Perf.Kind]

  var body: some View {
    let shown = kinds.compactMap { kind -> String? in
      guard let last = perf.last(kind), let median = perf.percentile(kind, 0.5) else { return nil }
      return "\(kind.rawValue) \(Self.ms(last)) (p50 \(Self.ms(median)))"
    }
    Text(shown.joined(separator: "  ·  "))
      .font(.system(size: 11, design: .monospaced))
      .foregroundStyle(Theme.success.opacity(0.8))
      .lineLimit(2)
      .frame(maxWidth: .infinity, alignment: .leading)
      .accessibilityLabel("Local store latency")
  }

  private static func ms(_ value: Double) -> String {
    value < 10 ? String(format: "%.1f ms", value) : String(format: "%.0f ms", value)
  }
}
