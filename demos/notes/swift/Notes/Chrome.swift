import ConvexEmbedded
import SwiftUI
import UIKit

// The states every screen shares (arch/demo-workspace.md §8.7): one look for empty, loading,
// offline, linked, sealed, refused and error. State is words; the only colour is a device's or a
// person's mark.

extension Image {
  init(_ icon: Icon) {
    self.init(systemName: icon.symbol)
  }
}

/// Where the device's link to the deployment and its unsent writes stand.
enum Phase: CaseIterable {
  case dialed, paused, synced, unsettled, offline, outdated, stopped

  /// The phase and the device's links as one or two sentences, nil while all is well.
  @MainActor static func words(_ connection: Connection, linked: Int) -> String? {
    let unsent = connection.stance.unsent
    let here =
      unsent == 0
      ? "Your edits are saved on this \(Device.model)."
      : unsent == 1 ? "1 edit is waiting to send." : "\(unsent) edits are waiting to send."
    let link = linked == 0 ? nil : linked == 1 ? "Linked to 1 of your devices." : "Linked to \(linked) of your devices."
    let said: String? =
      switch connection.stance.phase {
      case .synced: nil
      case .dialed: "Connecting."
      case .paused: "Waiting to sign in. \(here)"
      case .unsettled: unsent == 1 ? "Sending 1 edit." : "Sending \(unsent) edits."
      case .offline: "Offline. \(here)"
      case .outdated: "Update to keep syncing. \(here)"
      case .stopped: "Syncing stopped. \(here) It starts again when you reopen the app."
      }
    let joined = [said, link].compactMap { $0 }.joined(separator: " ")
    return joined.isEmpty ? nil : joined
  }

  /// The phase in a word or two.
  var short: String {
    switch self {
    case .synced: "Up to date"
    case .unsettled: "Sending"
    case .dialed: "Connecting"
    case .paused: "Waiting to sign in"
    case .offline: "Offline"
    case .outdated: "Needs an update"
    case .stopped: "Stopped"
    }
  }
}

/// Sync in one short phrase and its symbol, always shown: whether this device is up to date,
/// offline, or linked straight to another of its devices.
/// The sync badge, opening Settings. It alone reads the connection, so a write going out and
/// landing renders the badge and not the screen around it.
struct SyncButton: View {
  let app: AppModel
  let workspace: Workspace

  var body: some View {
    let linked = app.links
    Button {
      workspace.show(.settings)
    } label: {
      SyncBadge(connection: app.connection, linked: linked)
    }
    .accessibilityHint(Phase.words(app.connection, linked: linked) ?? "")
  }
}

struct SyncBadge: View {
  let connection: Connection
  let linked: Int
  /// One width for every glyph, so a change of glyph never moves the bar.
  @ScaledMetric(relativeTo: .subheadline) private var glyph: CGFloat = 20

  var body: some View {
    HStack(spacing: Theme.spaceXs) {
      Image(systemName: icon.symbol).frame(width: glyph)
      // The slot is as wide as the widest phrase, so a change of state never moves the bar: the
      // phase alone, never a count, which rises and falls with every keystroke (Settings says it).
      ZStack(alignment: .leading) {
        ForEach(Self.phrases, id: \.self) { Text($0).hidden().accessibilityHidden(true) }
        Text(Self.phrase(connection.stance.phase, linked: linked > 0))
      }
    }
    .font(.subheadline.weight(.medium))
    .padding(.horizontal, Theme.spaceSm)
    .foregroundStyle(connection.stance.phase == .synced && linked == 0 ? Theme.contentSecondary : Theme.contentPrimary)
    .lineLimit(1)
    .fixedSize()
  }

  private static func phrase(_ phase: Phase, linked: Bool) -> String {
    guard linked, phase != .paused else { return phase.short }
    return phase == .synced ? "Linked directly" : "\(phase.short) · linked"
  }

  private static let phrases = Array(
    Set(Phase.allCases.flatMap { phase in [false, true].map { phrase(phase, linked: $0) } })
  ).sorted()

  private var icon: Icon {
    if linked > 0 { return .nearby }
    switch connection.stance.phase {
    case .synced: return .synced
    case .unsettled, .dialed, .paused: return .unsettled
    case .offline, .outdated: return .offline
    case .stopped: return .refused
    }
  }
}

/// This device as the screens name it.
enum Device {
  @MainActor static var model: String { UIDevice.current.localizedModel }
}

/// A region with nothing in it: one line, one more, and at most one action.
struct EmptyState: View {
  let title: String
  let message: String
  /// An unsaid failure's typed code, under Details.
  var detail: String?
  var action: (String, () -> Void)?

  var body: some View {
    ContentUnavailableView {
      Text(title).font(.title3.weight(.semibold)).foregroundStyle(Theme.contentPrimary)
    } description: {
      Text(message).font(.subheadline).foregroundStyle(Theme.contentSecondary)
      if let detail { Details(code: detail).fixedSize() }
    } actions: {
      if let (label, run) = action {
        Button(label, action: run).buttonStyle(Ink(compact: true))
      }
    }
  }
}

/// A region waiting for its first answer: the frame renders, and one indicator, from the first
/// frame (docs/spec/principles.yaml, Deterministic: no row-shaped stand-ins).
struct LoadingState: View {
  var body: some View {
    ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
  }
}

/// A sealed value this device cannot read yet, or one that did not verify.
struct SealedState: View {
  enum Kind { case locked, awaited, forged }

  let kind: Kind

  static func of(_ failure: Failure?, lock: KeysState.Kind?) -> Kind? {
    switch failure?.code {
    case .unheld?: lock == .locked ? .locked : .awaited
    case .sealed?: .forged
    default: nil
    }
  }

  /// A page whose title reads as its envelope, which this device holds no key to open
  /// (docs/spec/fields/sealed.yaml, Delivered), else one a read refused.
  static func of(_ page: PageModel, lock: KeysState.Kind?) -> Kind? {
    if page.head?.sealed == true { return lock == .locked ? .locked : .awaited }
    return of(page.unavailable, lock: lock)
  }

  var body: some View {
    VStack(alignment: .leading, spacing: 2) {
      Text(title).font(.body).foregroundStyle(kind == .forged ? Theme.contentError : Theme.contentPrimary)
      Text(detail).font(.subheadline).foregroundStyle(Theme.contentSecondary)
    }
    .frame(maxWidth: .infinity, alignment: .leading)
  }

  private var title: String {
    switch kind {
    case .locked: "Only your added devices can open this"
    case .awaited: "Arriving"
    case .forged: "This couldn't be opened"
    }
  }

  private var detail: String {
    switch kind {
    case .locked: "Add this \(Device.model) from a device that already opens your sealed spaces."
    case .awaited: "It opens once this \(Device.model) has its key."
    case .forged: "It doesn't match what its writer sealed, so it stays closed."
    }
  }
}

/// Something that needs the person, as a row of an inset group: what happened and how to fix it,
/// with the one action, if any, as the row's tap.
struct Notice: View {
  let title: String
  /// A line under the title, such as a refused card's page; `""` keeps the line's height.
  var context: String?
  let detail: String
  var unread = false
  /// A refusal's code the app has no sentence for, under Details beside the notice's action.
  var code: String?
  var open: (() -> Void)?

  var body: some View {
    VStack(alignment: .leading, spacing: Theme.spaceXs) {
      if let open {
        Button(action: open) { label(chevron: true) }.buttonStyle(.plain)
      } else {
        label(chevron: false)
      }
      if let code { Details(code: code) }
    }
  }

  private func label(chevron: Bool) -> some View {
    HStack(alignment: .center, spacing: Theme.spaceMd) {
      if unread {
        Circle().fill(Theme.contentPrimary).frame(width: 7, height: 7).accessibilityLabel("New")
      }
      VStack(alignment: .leading, spacing: 2) {
        Text(title).font(.body).foregroundStyle(Theme.contentPrimary)
        if let context {
          Text(context.isEmpty ? " " : context).font(.subheadline).foregroundStyle(Theme.contentPrimary).lineLimit(1)
        }
        Text(detail).font(.subheadline).foregroundStyle(Theme.contentSecondary)
          .fixedSize(horizontal: false, vertical: true)
      }
      .frame(maxWidth: .infinity, alignment: .leading)
      if chevron { Chevron() }
    }
    .padding(.vertical, 2)
    .contentShape(.rect)
  }
}

/// A row's disclosure, as a navigation link draws it.
struct Chevron: View {
  var body: some View {
    Image(systemName: "chevron.right").font(.footnote.weight(.semibold)).foregroundStyle(.tertiary)
  }
}

/// What closes a paginated list: once it scrolls into view, as a lazy row appears, it reads the
/// next page, and it shows that read while it loads, or its failure with a retry. Keyed by each of
/// its reads' answers, which only grow, so it appears again after each page, an empty one too,
/// while the list still ends on screen.
struct Further: View {
  /// Where the list ends: a page ahead to read, a later page that failed, or every page read.
  enum End {
    case ahead
    case failed(Failure, reopen: () -> Void)
    case read
  }

  let end: End
  let answers: [Int]
  let load: () -> Void

  init(more: Bool, answers: [Int], load: @escaping () -> Void) {
    end = more ? .ahead : .read
    self.answers = answers
    self.load = load
  }

  init<Item>(_ pages: Pages<Item>) {
    end =
      if let failed = pages.failed { .failed(failed, reopen: { pages.reopen() }) }
      else if pages.more { .ahead }
      else { .read }
    answers = [pages.answers]
    load = { pages.loadMore() }
  }

  var body: some View {
    switch end {
    case .ahead:
      ProgressView().frame(maxWidth: .infinity).id(answers).onAppear(perform: load)
    case .failed(let failure, let reopen):
      FailureRow(failure: failure, dismiss: reopen)
    case .read:
      EmptyView()
    }
  }
}

/// A failure said in a row, with its dismiss.
struct FailureRow: View {
  let failure: Failure
  let dismiss: () -> Void

  var body: some View {
    HStack(alignment: .firstTextBaseline, spacing: Theme.spaceMd) {
      VStack(alignment: .leading, spacing: Theme.spaceXs) {
        Text(failure.message).font(.subheadline).foregroundStyle(Theme.contentError)
        if let detail = failure.detail { Details(code: detail) }
      }
      .frame(maxWidth: .infinity, alignment: .leading)
      Button("Dismiss", systemImage: "xmark", action: dismiss).labelStyle(.iconOnly)
        .font(.footnote.weight(.semibold)).foregroundStyle(Theme.contentSecondary)
    }
  }
}

/// An unsaid failure's typed code, behind a disclosure.
struct Details: View {
  let code: String
  @State private var open = false

  var body: some View {
    VStack(alignment: .leading, spacing: Theme.spaceXs) {
      Button {
        withAnimation(.snappy) { open.toggle() }
      } label: {
        HStack(spacing: 4) {
          Text("Details")
          Image(systemName: "chevron.right").font(.caption2.weight(.semibold)).rotationEffect(.degrees(open ? 90 : 0))
        }
      }
      .buttonStyle(.plain)
      .accessibilityValue(open ? "Shown" : "Hidden")
      if open {
        Text(code).font(.footnote.monospaced()).textSelection(.enabled)
      }
    }
    .font(.footnote)
    .foregroundStyle(Theme.contentSecondary)
  }
}

/// The primary button: ink, as Wallet and Apple Pay set theirs.
struct Ink: ButtonStyle {
  var compact = false

  func makeBody(configuration: Configuration) -> some View {
    Fill(configuration: configuration, compact: compact)
  }

  private struct Fill: View {
    let configuration: Configuration
    let compact: Bool
    @Environment(\.isEnabled) private var enabled

    var body: some View {
      configuration.label
        .font(.body.weight(.semibold))
        .foregroundStyle(enabled ? Theme.contentOnAccent : Theme.contentSecondary)
        .frame(maxWidth: compact ? nil : .infinity, minHeight: 50)
        .padding(.horizontal, compact ? Theme.spaceXl : 0)
        .background(
          enabled ? Theme.accentBase : Theme.lineStandard,
          in: RoundedRectangle(cornerRadius: Theme.radiusMedium, style: .continuous)
        )
        .opacity(configuration.isPressed ? 0.8 : 1)
        .contentShape(.rect)
    }
  }
}

/// The plain button under a primary one.
struct Quiet: ButtonStyle {
  func makeBody(configuration: Configuration) -> some View {
    configuration.label
      .font(.body)
      .foregroundStyle(Theme.contentPrimary)
      .frame(maxWidth: .infinity, minHeight: 44)
      .contentShape(.rect)
      .opacity(configuration.isPressed ? 0.5 : 1)
  }
}

extension View {
  /// An inset-grouped list on the app's porcelain, its rows the system's own cells, so a swiped row keeps
  /// its native shape.
  func grouped() -> some View {
    listStyle(.insetGrouped)
      .scrollContentBackground(.hidden)
      .background(Theme.backgroundPrimary)
      .listSectionSpacing(.compact)
  }
}

/// A section's header as iOS sets a prominent one: sentence case, title weight, ink.
struct Header: View {
  let text: String

  init(_ text: String) { self.text = text }

  var body: some View {
    Text(text).font(.title3.weight(.semibold)).foregroundStyle(Theme.contentPrimary).textCase(nil)
  }
}

/// A section's footer, in footnote graphite.
struct Footer: View {
  let text: String

  init(_ text: String) { self.text = text }

  var body: some View {
    Text(text).font(.footnote).foregroundStyle(Theme.contentSecondary)
  }
}

/// A device's mark: its rings in its hue, drawn from its key (`MarkShape`). A key that decodes to none
/// draws nothing.
struct DeviceMark: View {
  let key: String
  var size: CGFloat = 32

  var body: some View {
    let small = size < 30
    let geometry = small ? MarkShape.Geometry.small : .large
    Canvas { context, frame in
      guard let mark = MarkShape.decode(key, small: small) else { return }
      let hue = Theme.deviceHues[mark.hue]
      let scale = frame.width / 100
      let centre = CGPoint(x: frame.width / 2, y: frame.height / 2)
      for (k, ring) in mark.rings.enumerated() {
        let radius = geometry.radii[k] * scale
        for arc in ring {
          var path = Path()
          path.addArc(
            center: centre, radius: radius, startAngle: .degrees(arc.start),
            endAngle: .degrees(arc.start + arc.sweep), clockwise: false)
          context.stroke(
            path, with: .color(hue.opacity(1 - 0.18 * Double(k))),
            style: StrokeStyle(lineWidth: geometry.stroke * scale, lineCap: .round))
        }
      }
      let dot = geometry.dot * scale
      context.fill(
        Path(ellipseIn: CGRect(x: centre.x - dot, y: centre.y - dot, width: 2 * dot, height: 2 * dot)),
        with: .color(hue))
    }
    .frame(width: size, height: size)
    .accessibilityHidden(true)
  }
}

/// A person: their initial on a disc in their hue, keyed by their user id. The disc alone sizes the
/// mark, so neither the initial nor Dynamic Type nor a toolbar's proposal can stretch it.
struct PersonMark: View {
  let user: String
  let name: String
  var size: CGFloat = 28

  var body: some View {
    let hue = MarkShape.decode(user, subject: .person).map { Theme.deviceHues[$0.hue] } ?? Theme.contentSecondary
    Circle()
      .fill(hue)
      .overlay {
        Text(name.trimmingCharacters(in: .whitespacesAndNewlines).prefix(1).uppercased())
          .font(.system(size: size * 0.46, weight: .semibold))
          .lineLimit(1)
          .minimumScaleFactor(0.5)
          .foregroundStyle(Theme.contentOnAccent)
      }
      .frame(width: size, height: size)
      .clipShape(.circle)
      .fixedSize()
      .accessibilityHidden(true)
  }
}

/// The relative time a row shows, as a person reads it: under a minute ago is "now", as on every
/// client, never "20 seconds ago".
func relative(_ ms: Double) -> String {
  let at = Date(timeIntervalSince1970: ms / 1000)
  return (at.timeIntervalSinceNow > -60 ? .now : at).formatted(.relative(presentation: .named))
}

/// When something happened, to end a sentence: "today at 18:20", "Monday", "3 March".
func when(_ ms: Double) -> String {
  let date = Date(timeIntervalSince1970: ms / 1000)
  let calendar = Calendar.current
  let time = date.formatted(date: .omitted, time: .shortened)
  if calendar.isDateInToday(date) { return "today at \(time)" }
  if calendar.isDateInYesterday(date) { return "yesterday at \(time)" }
  if let days = calendar.dateComponents([.day], from: date, to: .now).day, days < 7 {
    return date.formatted(.dateTime.weekday(.wide))
  }
  return date.formatted(.dateTime.day().month(.wide))
}
