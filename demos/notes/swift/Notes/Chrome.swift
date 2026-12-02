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
  case connecting, synced, syncing, offline, outdated

  @MainActor static func of(_ connection: Connection) -> Phase {
    if connection.outdated { return .outdated }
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
    }
  }

  var symbol: String {
    switch self {
    case .connecting, .syncing: Icon.syncing.symbol
    case .synced: Icon.synced.symbol
    case .offline: Icon.offline.symbol
    case .outdated: Icon.refused.symbol
    }
  }

  var tone: Color {
    switch self {
    case .connecting, .syncing: Theme.statusSyncing
    case .synced: Theme.statusSynced
    case .offline: Theme.statusOffline
    case .outdated: Theme.statusRejected
    }
  }
}

/// The member links the session holds now.
func links(_ state: SessionState) -> Int {
  if case .open(let links, _) = state { links } else { 0 }
}

/// The status pill: the link's phase, and once a peer links, "Linked to 1 device" beside a
/// `status.peer` dot. A tap opens what stands behind it. Offline, a footnote counts the writes
/// still to send.
struct StatusPill: View {
  let connection: Connection
  let session: SessionState
  var compact = false
  @State private var shown = false

  var body: some View {
    let phase = Phase.of(connection)
    let linked = links(session)
    VStack(alignment: .leading, spacing: Theme.spaceXs) {
      Button {
        shown = true
      } label: {
        HStack(spacing: 6) {
          Image(systemName: phase.symbol)
            .foregroundStyle(phase.tone)
            .symbolEffect(.pulse, options: .repeating, isActive: phase == .connecting)
          if !(compact && phase == .synced && linked == 0) {
            Text(phase.label).foregroundStyle(Theme.contentSecondary)
          }
          if linked > 0 {
            Circle().fill(Theme.statusPeer).frame(width: 6, height: 6)
            Text(Self.linked(linked)).foregroundStyle(Theme.contentSecondary)
          }
        }
        .font(.figtree(Theme.sizeCaption, .medium))
        .padding(.horizontal, 10)
        .frame(minHeight: 26)
        .background(background(phase, linked), in: Capsule())
        .contentTransition(.opacity)
        .animation(.easeOut(duration: Theme.motionQuick), value: phase)
        .animation(.easeOut(duration: Theme.motionQuick), value: linked)
      }
      .buttonStyle(.plain)
      .accessibilityLabel(linked > 0 ? "\(phase.label), \(Self.linked(linked))" : phase.label)
      .popover(isPresented: $shown) {
        StatusDetail(connection: connection, session: session)
          .presentationCompactAdaptation(.popover)
      }
      if phase == .offline, !compact {
        Text(Self.unsent(connection.unsent))
          .font(.figtree(Theme.sizeFootnote)).foregroundStyle(Theme.contentTertiary)
      }
    }
  }

  private func background(_ phase: Phase, _ linked: Int) -> Color {
    if phase == .offline { return Theme.statusBackgroundOffline }
    if phase == .outdated { return Theme.statusBackgroundRejected }
    return linked > 0 ? Theme.statusBackgroundPeer : Theme.backgroundInset
  }

  static func linked(_ count: Int) -> String {
    count == 1 ? "Linked to 1 device" : "Linked to \(count) devices"
  }

  static func unsent(_ count: Int) -> String {
    count == 0 ? "Saved on this device" : "Saved on this device · \(count) to send"
  }
}

/// What stands behind the pill: the deployment's link, the writes to send, and the session.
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
      Text(Self.explain(phase, unsent: connection.unsent))
        .font(.figtree(Theme.sizeFootnote)).foregroundStyle(Theme.contentSecondary)
        .fixedSize(horizontal: false, vertical: true)
      Divider()
      Label {
        Text(linked > 0 ? StatusPill.linked(linked) : "No other device linked")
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
    case .offline: "\(StatusPill.unsent(unsent)). Edits continue and sync when the connection returns."
    case .syncing: "Sending \(unsent == 1 ? "1 edit" : "\(unsent) edits") to the deployment."
    case .synced: "Every edit on this device has reached the deployment."
    case .connecting: "Reaching the deployment."
    case .outdated: "The deployment runs a newer version. Update the app to keep syncing."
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
