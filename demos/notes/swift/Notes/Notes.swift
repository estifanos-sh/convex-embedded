import SwiftUI
import UIKit

/// The documents list: the pinned documents, then every document a page at a time, newest first;
/// a search of the titles; a button that creates a document and opens it.
struct NotesScreen: View {
  @Bindable var app: AppModel
  @State private var drawn = false
  @State private var frames = Frames()

  var body: some View {
    NavigationStack(path: $app.path) {
      ZStack {
        Theme.backgroundPrimary.ignoresSafeArea()
        ListArea(app: app)
      }
      .toolbar(.hidden, for: .navigationBar)
      .modifier(Chrome(app: app, shown: drawn))
      .navigationDestination(for: String.self) { id in
        NoteScreen(note: app.note(id), app: app)
      }
    }
    .onAppear { frames.after(1) { drawn = true } }
  }
}

/// Search is part of the first layout and the bar's items join from the second frame: swapping the
/// modifier in rebuilt the list under it, a hitch of ~120 ms.
private struct Chrome: ViewModifier {
  @Bindable var app: AppModel
  let shown: Bool

  func body(content: Content) -> some View {
    content
      .modifier(BottomBar(app: app, shown: shown))
      .searchable(text: $app.search, prompt: "Search documents")
  }
}

/// The rows, or what the list shows in place of them: the store opening, a failure, or no
/// documents. It reads the rows apart from the screen, so an answer renders it, not the navigation
/// stack.
private struct ListArea: View {
  let app: AppModel

  var body: some View {
    ZStack {
      // The list stays in place under every state, so the large title it carries never leaves
      // and returns when the first answer lands.
      DocumentList(app: app, pages: app.found ?? app.list)
      if shown != .rows {
        content.transition(.opacity)
      }
    }
    .animation(.smooth, value: shown)
  }

  private enum Shown: Equatable { case loading, failed, empty, rows }

  private var shown: Shown {
    let pages = app.found ?? app.list
    if pages.status == .loadingFirstPage { return pages.failure == nil ? .loading : .failed }
    return app.rows.isEmpty ? .empty : .rows
  }

  @ViewBuilder private var content: some View {
    let pages = app.found ?? app.list
    if pages.status == .loadingFirstPage {
      if let failure = pages.failure {
        Placeholder(title: "Couldn’t open documents", message: failure, error: true)
      } else {
        VStack(spacing: 12) {
          ProgressView().tint(Theme.accentBase)
          Text("Opening the embedded store…")
            .font(.figtree(Theme.sizeBody)).foregroundStyle(Theme.contentSecondary)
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
          .font(.figtree(Theme.sizeCaption)).foregroundStyle(Theme.contentTertiary)
          .listRowBackground(Color.clear)
          .listRowSeparator(.hidden)
      }
      ForEach(rows) { document in
        DocumentRow(
          document: document, pinned: pinned.contains(document.id), opening: app.opening?.id == document.id
        ) {
          app.tap(document.id)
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
          .tint(Theme.accentBase)
        }
        .onAppear {
          if document.id == rows.last?.id { pages.loadMore() }
        }
      }
      if pages.status == .loadingMore {
        ProgressView().tint(Theme.accentBase)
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

/// A row a tap is opening stays highlighted, as a table cell stays selected until the screen it
/// pushes is on.
private struct DocumentRow: View {
  let document: Summary
  let pinned: Bool
  let opening: Bool
  let open: () -> Void
  let pin: () -> Void

  var body: some View {
    HStack(spacing: 12) {
      Button(action: open) {
        HStack(spacing: 12) {
          Image(systemName: "doc.text")
            .font(.figtree(Theme.sizeHeadline)).foregroundStyle(Theme.contentTertiary)
          VStack(alignment: .leading, spacing: 4) {
            Text(document.title.isEmpty ? "Untitled" : document.title)
              .font(.figtree(Theme.sizeBody, .semibold)).foregroundStyle(Theme.contentPrimary)
              .lineLimit(1)
            // Formatted to a plain string: `Text(_:format:)` resolves through an attributed
            // string, whose attribute scopes are reflected the first time a row renders.
            Text(Self.updated.format(Date(timeIntervalSince1970: document.updatedAt / 1000)))
              .font(.figtree(Theme.sizeCaption)).foregroundStyle(Theme.contentTertiary)
          }
          Spacer(minLength: 0)
        }
        .contentShape(Rectangle())
      }
      .buttonStyle(.plain)
      .accessibilityHint(opening ? "Opening; tap again to cancel" : "Opens this document")
      Button(action: pin) {
        Image(systemName: pinned ? "star.fill" : "star")
          .font(.figtree(Theme.sizeText))
          .foregroundStyle(pinned ? Theme.contentAccent : Theme.contentTertiary)
          .frame(width: 32, height: 32)
      }
      .buttonStyle(.borderless)
      .accessibilityLabel(pinned ? "Unpin document" : "Pin document")
      Image(systemName: "chevron.right")
        .font(.figtree(Theme.sizeFootnote, .semibold)).foregroundStyle(Theme.contentTertiary)
    }
    .padding(.horizontal, 12)
    .frame(minHeight: 62)
    .background(opening ? Theme.backgroundTertiary : Theme.backgroundSecondary, in: RoundedRectangle(cornerRadius: Theme.radiusSmall, style: .continuous))
    .overlay(RoundedRectangle(cornerRadius: Theme.radiusSmall, style: .continuous).stroke(Theme.lineStandard))
  }

  private static let updated = Date.FormatStyle().month(.abbreviated).day().hour().minute()
}

/// The search field and the create button in the bottom toolbar, as iOS 26's Notes places them;
/// earlier systems keep search under the title and the button at the toolbar's end.
/// Each item reads the model in its own body, so the link opening or a create starting renders
/// that item, not the navigation stack the bar belongs to.
private struct BottomBar: ViewModifier {
  let app: AppModel
  let shown: Bool

  func body(content: Content) -> some View {
    if #available(iOS 26.0, *) {
      content.toolbar {
        if shown {
          DefaultToolbarItem(kind: .search, placement: .bottomBar)
          ToolbarSpacer(.fixed, placement: .bottomBar)
          ToolbarItem(placement: .bottomBar) { ListSync(connection: app.connection) }
          ToolbarSpacer(.fixed, placement: .bottomBar)
          ToolbarItem(placement: .bottomBar) { CreateButton(app: app) }
        }
      }
    } else {
      content.toolbar {
        if shown {
          ToolbarItem(placement: .bottomBar) { ListSync(connection: app.connection) }
          ToolbarItem(placement: .bottomBar) { Spacer() }
          ToolbarItem(placement: .bottomBar) { CreateButton(app: app) }
        }
      }
    }
  }
}

private struct ListSync: View {
  let connection: Connection

  var body: some View {
    SyncIcon(
      link: connection.link, pending: connection.pending, outdated: connection.outdated, saving: false,
      failure: nil)
  }
}

private struct CreateButton: View {
  let app: AppModel

  var body: some View {
    let creating = app.creating
    Button {
      Task { await app.create() }
    } label: {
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

enum Phase: CaseIterable {
  case connecting, synced, syncing, offline, saving, retry, outdated

  var label: String {
    switch self {
    case .connecting: "Connecting"
    case .synced: "Synced"
    case .syncing: "Syncing"
    case .offline: "Saved offline"
    case .saving: "Saving"
    case .retry: "Retry"
    case .outdated: "Update to keep syncing"
    }
  }

  var symbol: String {
    switch self {
    case .connecting: "icloud"
    case .synced: "checkmark.icloud"
    case .syncing: "icloud.and.arrow.up"
    case .offline: "icloud.slash"
    case .saving: "icloud.and.arrow.up"
    case .retry: "exclamationmark.icloud"
    case .outdated: "exclamationmark.triangle"
    }
  }

  var tone: Color {
    switch self {
    case .connecting, .syncing, .saving: Theme.statusSyncing
    case .synced: Theme.statusSynced
    case .offline: Theme.statusOffline
    case .retry, .outdated: Theme.statusRejected
    }
  }
}

/// The phase on screen: one that holds for less than two frames never reaches it.
@MainActor
@Observable
final class Status {
  var shown: Phase?
  @ObservationIgnored private let frames = Frames()

  /// Synced only while the socket is open and the deployment has settled every write
  /// (`docs/spec/sync/status.yaml, Inflight`).
  static func phase(
    link: Connection.Link, pending: Bool, outdated: Bool, saving: Bool, failure: String?
  ) -> Phase {
    if outdated { return .outdated }
    if failure != nil { return .retry }
    if saving { return .saving }
    switch link {
    case .online: return pending ? .syncing : .synced
    case .offline: return .offline
    case .starting: return .connecting
    }
  }

  func show(_ next: Phase) {
    frames.after(2) { [self] in
      withAnimation(.smooth(duration: 0.35)) { shown = next }
    }
  }
}

/// The same status as one icon beside the search field; a tap retries only on a failure.
struct SyncIcon: View {
  let link: Connection.Link
  let pending: Bool
  let outdated: Bool
  let saving: Bool
  let failure: String?
  var retry: (() -> Void)?
  @State private var status = Status()

  var body: some View {
    let target = Status.phase(
      link: link, pending: pending, outdated: outdated, saving: saving, failure: failure)
    let phase = status.shown ?? target
    Button {
      retry?()
    } label: {
      Image(systemName: phase.symbol)
        .foregroundStyle(phase == .synced ? Theme.contentSecondary : phase.tone)
        .id(phase)
        .transition(.blurReplace)
        .symbolEffect(.pulse, options: .repeating, isActive: phase == .connecting)
    }
    .buttonStyle(.plain)
    .disabled(failure == nil)
    .accessibilityLabel(failure.map { "\(phase.label): \($0)" } ?? phase.label)
    .onChange(of: target) { _, next in status.show(next) }
  }
}

/// Where the document's writes and the device's link to the deployment stand, as the Expo demo
/// tells it (`demos/notes/native/src/status.ts`).
struct StatusPill: View {
  let link: Connection.Link
  let pending: Bool
  let outdated: Bool
  let saving: Bool
  let failure: String?
  var retry: (() -> Void)?
  @State private var status = Status()

  private var target: Phase {
    Status.phase(link: link, pending: pending, outdated: outdated, saving: saving, failure: failure)
  }

  var body: some View {
    let phase = status.shown ?? target
    Button {
      retry?()
    } label: {
      // Every phase laid out unseen keeps the pill as wide as its widest label, so a change of
      // phase never moves the toolbar around it.
      ZStack {
        ForEach(Phase.allCases, id: \.self) { Self.content($0).hidden() }
        Self.content(phase)
          .id(phase)
          .transition(.blurReplace)
          .symbolEffect(.pulse, options: .repeating, isActive: phase == .connecting)
      }
      .font(.footnote.weight(.semibold))
      .padding(.horizontal, 12)
      .frame(minHeight: 30)
      .modifier(PillBackground())
    }
    .buttonStyle(.plain)
    .disabled(failure == nil)
    .accessibilityLabel(failure.map { "\(phase.label): \($0)" } ?? phase.label)
    .onChange(of: target) { _, next in status.show(next) }
  }

  private static func content(_ phase: Phase) -> some View {
    HStack(spacing: 5) {
      Image(systemName: phase.symbol).foregroundStyle(phase.tone)
      Text(phase.label).foregroundStyle(Theme.contentSecondary)
    }
  }
}

/// iOS 26 sets a toolbar item on Liquid Glass of its own; earlier systems get the material the
/// pill would otherwise lack.
private struct PillBackground: ViewModifier {
  func body(content: Content) -> some View {
    if #available(iOS 26.0, *) {
      content
    } else {
      content.background(.thinMaterial, in: Capsule())
    }
  }
}

/// Runs a change once the display has drawn `count` frames with nothing newer asked for, so a
/// state that holds for less than that never reaches the screen.
@MainActor
final class Frames: NSObject {
  private var link: CADisplayLink?
  private var left = 0
  private var run: (() -> Void)?

  func after(_ count: Int, _ change: @escaping () -> Void) {
    left = count
    run = change
    guard link == nil else { return }
    let started = CADisplayLink(target: self, selector: #selector(tick))
    // A frame is a 60 Hz one on every display, so two frames are the same span on a 120 Hz one.
    started.preferredFrameRateRange = CAFrameRateRange(minimum: 60, maximum: 60, preferred: 60)
    started.add(to: .main, forMode: .common)
    link = started
  }

  @objc private func tick() {
    left -= 1
    guard left <= 0 else { return }
    link?.invalidate()
    link = nil
    let change = run
    run = nil
    change?()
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
    .font(.figtree(Theme.sizeFootnote))
    .foregroundStyle(Theme.contentError)
    .padding(12)
    .background(Theme.backgroundError, in: RoundedRectangle(cornerRadius: Theme.radiusSmall, style: .continuous))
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
        .font(.figtree(Theme.sizeTitle, .bold)).foregroundStyle(Theme.contentPrimary)
      Text(message)
        .font(.figtree(Theme.sizeBody)).foregroundStyle(error ? Theme.contentError : Theme.contentSecondary)
        .textSelection(.enabled)
      if let (label, run) = action {
        Button(label, action: run)
          .font(.figtree(Theme.sizeBody, .bold))
          .foregroundStyle(Theme.contentOnAccent)
          .padding(.horizontal, 20)
          .frame(minHeight: 46)
          .background(Theme.accentBase, in: RoundedRectangle(cornerRadius: Theme.radiusSmall, style: .continuous))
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
      .foregroundStyle(Theme.statusSynced.opacity(0.8))
      .lineLimit(2, reservesSpace: true)
      .frame(maxWidth: .infinity, alignment: .leading)
      .accessibilityLabel("Local store latency")
  }

  private static func ms(_ value: Double) -> String {
    value < 10 ? String(format: "%.1f ms", value) : String(format: "%.0f ms", value)
  }
}
