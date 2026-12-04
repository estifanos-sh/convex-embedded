import ConvexMobile
import SwiftUI
import UIKit

// The states every screen shares (arch/demo-workspace.md §8.7): one look for empty, loading,
// offline, linked, sealed, refused and error, the same words as the web, React Native and Android
// apps.

extension Image {
  init(_ icon: Icon) {
    self.init(systemName: icon.symbol)
  }
}

/// Where the device's link to the deployment, its unsent writes and its peer session stand.
enum Phase: CaseIterable {
  case connecting, synced, syncing, offline, outdated, stopped

  @MainActor static func of(_ connection: Connection) -> Phase {
    if connection.outdated { return .outdated }
    if connection.failure != nil { return .stopped }
    switch connection.link {
    case .online: return connection.pending ? .syncing : .synced
    case .offline: return .offline
    case .starting: return .connecting
    }
  }

  var label: String {
    switch self {
    case .connecting: "Connecting"
    case .synced: "Synced"
    case .syncing: "Syncing"
    case .offline: "Offline"
    case .outdated: "Update to keep syncing"
    case .stopped: "Sync stopped"
    }
  }

  var symbol: String {
    switch self {
    case .connecting, .syncing: Icon.syncing.symbol
    case .synced: Icon.synced.symbol
    case .offline: Icon.offline.symbol
    case .outdated, .stopped: Icon.refused.symbol
    }
  }

  var tone: Color {
    switch self {
    case .connecting, .syncing: Theme.statusSyncing
    case .synced: Theme.statusSynced
    case .offline: Theme.statusOffline
    case .outdated, .stopped: Theme.statusRejected
    }
  }
}

/// The member links the session holds now.
func links(_ state: SessionState) -> Int {
  if case .open(let links, _) = state { links } else { 0 }
}

/// Where this device's writes stand, as one glyph in the phase's tone beside the account, with a
/// `status.peer` dot once a peer links. A tap opens what stands behind it; its words are the
/// glyph's accessibility label.
struct StatusGlyph: View {
  let connection: Connection
  let session: SessionState
  @State private var shown = false

  var body: some View {
    let phase = Phase.of(connection)
    let linked = links(session)
    Button {
      shown = true
    } label: {
      HStack(spacing: 3) {
        Image(systemName: phase.symbol)
          .font(.system(size: 15, weight: .medium))
          .foregroundStyle(phase.tone)
          .symbolEffect(.pulse, options: .repeating, isActive: phase == .connecting)
          .contentTransition(.symbolEffect(.replace))
        if linked > 0 {
          Circle().fill(Theme.statusPeer).frame(width: 6, height: 6)
        }
      }
      .animation(.easeOut(duration: Theme.motionQuick), value: phase)
      .animation(.easeOut(duration: Theme.motionQuick), value: linked)
    }
    .accessibilityLabel(
      Self.spoken(phase, linked: linked, unsent: connection.unsent, failure: connection.failure))
    .popover(isPresented: $shown) {
      StatusDetail(connection: connection, session: session)
        .presentationCompactAdaptation(.popover)
    }
  }

  static func spoken(_ phase: Phase, linked: Int, unsent: Int, failure: ClientError?) -> String {
    [
      phase.label, Self.code(failure), linked > 0 ? Self.linked(linked) : nil,
      phase == .offline || phase == .stopped ? Self.unsent(unsent) : nil,
    ]
    .compactMap { $0 }.joined(separator: ", ")
  }

  /// The code sync stopped by, as the failure carries it.
  static func code(_ failure: ClientError?) -> String? {
    guard case .EmbeddedError(_, let code, _)? = failure else { return nil }
    return code.rawValue
  }

  static func linked(_ count: Int) -> String {
    count == 1 ? "Linked to 1 device" : "Linked to \(count) devices"
  }

  static func unsent(_ count: Int) -> String {
    count == 0 ? "Saved on this device" : "Saved on this device · \(count) to send"
  }
}

/// What stands behind the status glyph: the deployment's link, the writes to send, and the session.
private struct StatusDetail: View {
  let connection: Connection
  let session: SessionState

  var body: some View {
    let phase = Phase.of(connection)
    let linked = links(session)
    VStack(alignment: .leading, spacing: Theme.spaceMd) {
      Label {
        Text(phase.label).font(.figtree(Theme.sizeLabel, .medium))
      } icon: {
        Image(systemName: phase.symbol).foregroundStyle(phase.tone)
      }
      if case .EmbeddedError(let message, let code, _)? = connection.failure {
        Text(code.rawValue)
          .font(.system(size: Theme.sizeFootnote, design: .monospaced))
          .foregroundStyle(Theme.statusRejected)
          .textSelection(.enabled)
        Text(message)
          .font(.figtree(Theme.sizeFootnote)).foregroundStyle(Theme.contentSecondary)
          .fixedSize(horizontal: false, vertical: true)
      }
      Text(Self.explain(phase, unsent: connection.unsent))
        .font(.figtree(Theme.sizeFootnote)).foregroundStyle(Theme.contentSecondary)
        .fixedSize(horizontal: false, vertical: true)
      Divider()
      Label {
        Text(linked > 0 ? StatusGlyph.linked(linked) : "No other device linked")
          .font(.figtree(Theme.sizeLabel, .medium))
      } icon: {
        Image(.nearby).foregroundStyle(linked > 0 ? Theme.statusPeer : Theme.contentTertiary)
      }
      Text("Your devices on the same network exchange edits directly, before the deployment answers.")
        .font(.figtree(Theme.sizeFootnote)).foregroundStyle(Theme.contentSecondary)
        .fixedSize(horizontal: false, vertical: true)
    }
    .padding(Theme.spaceLg)
    .frame(width: 300)
  }

  private static func explain(_ phase: Phase, unsent: Int) -> String {
    switch phase {
    case .offline: "\(StatusGlyph.unsent(unsent)). Edits continue and sync when the connection returns."
    case .syncing: "Sending \(unsent == 1 ? "1 edit" : "\(unsent) edits") to the deployment."
    case .synced: "Every edit on this device has reached the deployment."
    case .connecting: "Reaching the deployment."
    case .outdated: "The deployment runs a newer version. Update the app to keep syncing."
    case .stopped: "\(StatusGlyph.unsent(unsent)). Edits continue here; sync resumes when the network returns or the app reopens."
    }
  }
}

/// A region with nothing in it: the meaning's icon, one line, one more, and at most one action.
struct EmptyState: View {
  let icon: Icon
  let title: String
  let message: String
  var action: (String, () -> Void)?

  var body: some View {
    VStack(spacing: Theme.spaceSm) {
      Image(icon)
        .font(.system(size: 32))
        .foregroundStyle(Theme.contentTertiary)
        .padding(.bottom, Theme.spaceXs)
      Text(title)
        .font(.figtree(Theme.sizeHeadline, .semibold)).foregroundStyle(Theme.contentPrimary)
      Text(message)
        .font(.figtree(Theme.sizeBody)).foregroundStyle(Theme.contentSecondary)
      if let (label, run) = action {
        Button(label, action: run)
          .buttonStyle(.borderedProminent)
          .font(.figtree(Theme.sizeLabel, .semibold))
          .padding(.top, Theme.spaceSm)
      }
    }
    .multilineTextAlignment(.center)
    .frame(maxWidth: 340)
    .padding(Theme.spaceXxl)
    .frame(maxWidth: .infinity, maxHeight: .infinity)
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
  enum Kind { case locked, waiting, forged }

  let kind: Kind

  static func of(_ failure: Failure?, lock: KeysState.Kind?) -> Kind? {
    switch failure?.code {
    case .pending?: lock == .locked ? .locked : .waiting
    case .sealed?: .forged
    default: nil
    }
  }

  var body: some View {
    HStack(spacing: Theme.spaceSm) {
      Image(kind == .forged ? .refused : .sealed)
      Text(text).frame(maxWidth: .infinity, alignment: .leading)
    }
    .font(.figtree(Theme.sizeFootnote, .medium))
    .foregroundStyle(kind == .forged ? Theme.statusRejected : Theme.contentSecondary)
    .padding(Theme.spaceMd)
    .background(
      kind == .forged ? Theme.statusBackgroundRejected : Theme.backgroundInset,
      in: RoundedRectangle(cornerRadius: Theme.radiusSmall, style: .continuous))
  }

  private var text: String {
    switch kind {
    case .locked: "Encrypted. Unlock this device to read it"
    case .waiting: "Waiting for the key"
    case .forged: "This content could not be verified"
    }
  }
}

/// A typed failure, inline, with one action where one exists.
struct ErrorBanner: View {
  let message: String
  let dismiss: () -> Void

  var body: some View {
    HStack(alignment: .top, spacing: Theme.spaceSm) {
      Image(.refused)
      Text(message).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
      Button("Dismiss", systemImage: "xmark", action: dismiss).labelStyle(.iconOnly)
    }
    .font(.figtree(Theme.sizeFootnote))
    .foregroundStyle(Theme.contentError)
    .padding(Theme.spaceMd)
    .background(Theme.backgroundError, in: RoundedRectangle(cornerRadius: Theme.radiusSmall, style: .continuous))
  }
}

/// A write the deployment refused, as a top banner with the action that opens its history.
struct RefusedBanner: View {
  let refused: Refused
  let view: () -> Void
  let dismiss: () -> Void

  var body: some View {
    HStack(alignment: .top, spacing: Theme.spaceSm) {
      Image(.refused).foregroundStyle(Theme.statusRejected)
      Text("Your edit to \(refused.title) was refused: \(refused.reason). It is kept in History.")
        .foregroundStyle(Theme.contentPrimary)
        .frame(maxWidth: .infinity, alignment: .leading)
      Button("View", action: view).font(.figtree(Theme.sizeFootnote, .semibold))
      Button("Dismiss", systemImage: "xmark", action: dismiss).labelStyle(.iconOnly)
        .foregroundStyle(Theme.contentTertiary)
    }
    .font(.figtree(Theme.sizeFootnote))
    .padding(Theme.spaceMd)
    .background(Theme.backgroundSecondary, in: RoundedRectangle(cornerRadius: Theme.radiusMedium, style: .continuous))
    .overlay(
      RoundedRectangle(cornerRadius: Theme.radiusMedium, style: .continuous).stroke(Theme.statusRejected.opacity(0.4)))
    .shadow(color: Theme.shadowE2, radius: Theme.elevationE2Blur / 2, y: Theme.elevationE2Y)
    .padding(.horizontal, Theme.spaceLg)
    .sensoryFeedback(.error, trigger: refused.id)
  }
}

/// A person's initials on their presence color, the color drawn from their name so every app
/// gives one person one color.
struct Avatar: View {
  let name: String
  var size: CGFloat = 28

  var body: some View {
    Text(String(name.prefix(1)).uppercased())
      .font(.figtree(size * 0.45, .semibold))
      .foregroundStyle(Theme.contentOnAccent)
      .frame(width: size, height: size)
      .background(Self.color(name), in: Circle())
      .accessibilityHidden(true)
  }

  private static let colors = [
    Theme.presenceBrown, Theme.presenceRed, Theme.presenceOrange, Theme.presenceYellow, Theme.presenceGreen,
    Theme.presenceBlue, Theme.presencePurple, Theme.presencePink,
  ]

  static func color(_ name: String) -> Color {
    let sum = name.lowercased().unicodeScalars.reduce(0) { $0 &+ Int($1.value) }
    return colors[sum % colors.count]
  }
}

/// A tag as a wash chip.
struct Chip: View {
  let text: String
  var remove: (() -> Void)?

  var body: some View {
    HStack(spacing: Theme.spaceXs) {
      Text(text)
      if let remove {
        Button("Remove \(text)", systemImage: "xmark", action: remove)
          .labelStyle(.iconOnly)
          .font(.system(size: 9, weight: .bold))
      }
    }
    .font(.figtree(Theme.sizeCaption, .medium))
    .foregroundStyle(Theme.contentSecondary)
    .padding(.horizontal, Theme.spaceSm)
    .frame(height: 24)
    .background(Theme.washGray.opacity(0.6), in: Capsule())
  }
}

/// The relative time a row shows, as a person reads it.
func relative(_ ms: Double) -> String {
  Date(timeIntervalSince1970: ms / 1000).formatted(.relative(presentation: .named))
}
