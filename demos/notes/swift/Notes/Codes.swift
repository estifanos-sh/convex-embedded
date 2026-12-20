import CoreImage
import CoreImage.CIFilterBuiltins
import SwiftUI
import VisionKit

/// The modules of a QR code that carries `text` as it is (docs/spec/sync/keys.yaml, Texts), from
/// CoreImage's generator: the quiet zone trimmed, `true` where a module is dark.
struct Modules: Equatable {
  let size: Int
  let dark: [Bool]

  init?(_ text: String, correction: String = "Q") {
    let filter = CIFilter.qrCodeGenerator()
    filter.message = Data(text.utf8)
    filter.correctionLevel = correction
    guard let output = filter.outputImage,
      let image = CIContext().createCGImage(output, from: output.extent)
    else { return nil }
    let width = image.width
    var pixels = [UInt8](repeating: 0, count: width * width)
    guard
      let context = CGContext(
        data: &pixels, width: width, height: width, bitsPerComponent: 8, bytesPerRow: width,
        space: CGColorSpaceCreateDeviceGray(), bitmapInfo: CGImageAlphaInfo.none.rawValue)
    else { return nil }
    context.draw(image, in: CGRect(x: 0, y: 0, width: width, height: width))
    let lit = pixels.map { $0 < 128 }
    let rows = (0..<width).filter { row in (0..<width).contains { lit[row * width + $0] } }
    guard let top = rows.first, let bottom = rows.last else { return nil }
    let size = bottom - top + 1
    var dark = [Bool](repeating: false, count: size * size)
    for row in 0..<size {
      for column in 0..<size { dark[row * size + column] = lit[(top + row) * width + top + column] }
    }
    self.size = size
    self.dark = dark
  }

  /// Whether the module at `row`, `column` belongs to one of the three finder patterns.
  func finder(_ row: Int, _ column: Int) -> Bool {
    (row < 7 && column < 7) || (row < 7 && column >= size - 7) || (row >= size - 7 && column < 7)
  }
}

/// A code drawn in ink: square modules, the finder patterns as rounded squares, and in the middle
/// the mark of the key it carries, which correction level Q reads through.
struct CodeView: View {
  let text: String
  var mark: String?
  var side: CGFloat = 232

  var body: some View {
    let modules = Modules(text)
    Canvas { context, size in
      guard let modules else { return }
      let unit = size.width / CGFloat(modules.size)
      let clear = mark == nil ? 0 : Int((CGFloat(modules.size) * 0.3).rounded(.up)) | 1
      let low = (modules.size - clear) / 2
      let ink = GraphicsContext.Shading.color(Self.ink)
      for row in 0..<modules.size {
        for column in 0..<modules.size where modules.dark[row * modules.size + column] {
          if modules.finder(row, column) { continue }
          if clear > 0, (low..<(low + clear)).contains(row), (low..<(low + clear)).contains(column) { continue }
          let dot = CGRect(x: CGFloat(column) * unit, y: CGFloat(row) * unit, width: unit, height: unit)
            .insetBy(dx: unit * 0.06, dy: unit * 0.06)
          context.fill(Path(roundedRect: dot, cornerRadius: unit * 0.15), with: ink)
        }
      }
      for (row, column) in [(0, 0), (0, modules.size - 7), (modules.size - 7, 0)] {
        let outer = CGRect(x: CGFloat(column) * unit, y: CGFloat(row) * unit, width: 7 * unit, height: 7 * unit)
        context.stroke(
          Path(roundedRect: outer.insetBy(dx: unit / 2, dy: unit / 2), cornerRadius: unit * 1.6), with: ink,
          lineWidth: unit)
        context.fill(Path(roundedRect: outer.insetBy(dx: 2 * unit, dy: 2 * unit), cornerRadius: unit * 0.8), with: ink)
      }
    }
    .frame(width: side, height: side)
    .overlay {
      if let mark { DeviceMark(key: mark, size: side * 0.26).environment(\.colorScheme, .light) }
    }
    .padding(Theme.spaceLg)
    .background(Color.white, in: RoundedRectangle(cornerRadius: Theme.cornerGroup, style: .continuous))
    .accessibilityLabel("Code")
  }

  /// Light ink in either appearance: a camera reads dark modules on a light ground.
  private static let ink = Color(uiColor: Theme.UI.contentPrimary.resolvedColor(with: UITraitCollection(userInterfaceStyle: .light)))
}

/// The camera, reading the first QR code in view anywhere in the frame: VisionKit's scanner draws no
/// frame for the user to fill, and a read gives haptic feedback.
struct Scanner: UIViewControllerRepresentable {
  let read: (String) -> Void

  static var available: Bool { DataScannerViewController.isSupported && DataScannerViewController.isAvailable }

  func makeUIViewController(context: Context) -> DataScannerViewController {
    let scanner = DataScannerViewController(
      recognizedDataTypes: [.barcode(symbologies: [.qr])], qualityLevel: .balanced,
      recognizesMultipleItems: false, isHighFrameRateTrackingEnabled: false, isHighlightingEnabled: true)
    scanner.delegate = context.coordinator
    try? scanner.startScanning()
    return scanner
  }

  func updateUIViewController(_ scanner: DataScannerViewController, context: Context) {
    context.coordinator.read = read
    if !scanner.isScanning { try? scanner.startScanning() }
  }

  static func dismantleUIViewController(_ scanner: DataScannerViewController, coordinator: Coordinator) {
    scanner.stopScanning()
  }

  func makeCoordinator() -> Coordinator { Coordinator(read: read) }

  final class Coordinator: NSObject, DataScannerViewControllerDelegate {
    var read: (String) -> Void
    private var last: String?

    init(read: @escaping (String) -> Void) {
      self.read = read
    }

    func dataScanner(_ scanner: DataScannerViewController, didAdd added: [RecognizedItem], allItems: [RecognizedItem]) {
      for item in added {
        guard case .barcode(let code) = item, let text = code.payloadStringValue, text != last else { continue }
        last = text
        UINotificationFeedbackGenerator().notificationOccurred(.success)
        read(text)
        return
      }
    }
  }
}

/// One scanner for every code: `keys.unlock` decides what a text does, so the sheet never asks
/// which kind the user holds. Typing the text is the same call, for a camera that cannot read.
/// Adding a device stops at its request first: the new device's mark, to compare with the one on
/// its screen, and one confirmation with the device owner's authentication.
struct ScanSheet: View {
  let workspace: Workspace
  let scanning: Purpose
  @Environment(\.dismiss) private var dismiss
  @State private var typed = ""
  @State private var typing = !Scanner.available
  @State private var state = Progress.idle
  @State private var request: String?

  init(workspace: Workspace, scanning: Purpose, request: String? = nil) {
    self.workspace = workspace
    self.scanning = scanning
    _request = State(initialValue: request)
  }

  private enum Progress: Equatable {
    case idle, busy
    case failed(Failure)
  }

  var body: some View {
    NavigationStack {
      Group {
        if let request {
          Approval(workspace: workspace, request: request, busy: state == .busy, failure: failure) {
            add(request)
          } cancel: {
            dismiss()
          }
        } else {
          reader
        }
      }
      .background(Theme.backgroundTertiary)
      .navigationTitle(request == nil ? title : "")
      .navigationBarTitleDisplayMode(.inline)
      .toolbar {
        if request == nil {
          ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
        }
      }
    }
    .presentationDetents(request == nil ? [.large] : [.medium, .large])
    .presentationDragIndicator(.visible)
  }

  private var failure: Failure? {
    if case .failed(let failure) = state { failure } else { nil }
  }

  private var reader: some View {
    VStack(alignment: .leading, spacing: Theme.spaceLg) {
      Text(prompt).font(.subheadline).foregroundStyle(Theme.contentSecondary)
      if let shown {
        LinkCode(link: shown).padding(.top, Theme.spaceLg)
      } else if typing {
        TextField(placeholder, text: $typed, axis: .vertical)
          .textInputAutocapitalization(.characters)
          .autocorrectionDisabled()
          .padding(Theme.spaceLg)
          .background(Theme.backgroundSecondary, in: RoundedRectangle(cornerRadius: Theme.cornerField, style: .continuous))
        Button("Continue") { read(typed) }
          .buttonStyle(Ink())
          .disabled(typed.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || state == .busy)
      } else {
        Scanner { text in read(text) }
          .clipShape(RoundedRectangle(cornerRadius: Theme.cornerGroup, style: .continuous))
          .frame(maxHeight: 420)
      }
      if state == .busy {
        ProgressView().frame(maxWidth: .infinity)
      }
      if let failure {
        FailureRow(failure: failure) { state = .idle }
      }
      Spacer(minLength: 0)
      if Scanner.available {
        Button(toggle) { typing.toggle() }.buttonStyle(Quiet())
      }
    }
    .padding(Theme.spaceXl)
  }

  private var title: String {
    switch scanning {
    case .unlock: "Add this \(Device.model)"
    case .add: "Add a device"
    case .verify: "Verify"
    case .join: "Scan to join"
    }
  }

  /// What to do, for what the sheet shows: the camera, or the field, or for `.add` this account's
  /// link code, since a new device draws its request only as a code (docs/spec/sync/keys.yaml, Texts).
  private var prompt: String {
    switch (scanning, typing) {
    case (.unlock, false):
      "On a device that already opens your sealed spaces, open Settings, tap your name and choose Show a code to scan. Scan that code here."
    case (.unlock, true):
      "On a device that already opens your sealed spaces, open Settings, tap your name and choose Show a code to scan. Type that code here, or your recovery code."
    case (.add, false): "On the new device, sign in as \(workspace.name). It shows a code: scan it here."
    case (.add, true) where shown == nil:
      "On the new device, sign in as \(workspace.name). Type the code it shows here."
    case (.add, true):
      Scanner.available
        ? "On the new device, sign in as \(workspace.name) and choose Use a recovery code. Then scan this code, or type it."
        : "On the new device, sign in as \(workspace.name). This \(Device.model) has no camera to scan the code it shows, so instead choose Use a recovery code there, and scan this code or type it."
    case (.verify, false): "Scan the code on their phone. It shows you're sharing with them, not someone posing as them."
    case (.verify, true): "Type the 40 digits under the code on their phone. It shows you're sharing with them, not someone posing as them."
    case (.join, false): "Scan the invite code a member of the space shows you."
    case (.join, true): "Paste the invite link a member of the space sent you."
    }
  }

  /// This account's link code, which a new device scans or types when this one cannot read its code.
  private var shown: String? {
    scanning == .add && typing ? workspace.keys.value?.link : nil
  }

  private var toggle: String {
    switch (scanning, typing) {
    case (.add, false): "Show a code for it to scan instead"
    case (.add, true): "Scan its code instead"
    case (_, false): "Type the code instead"
    case (_, true): "Scan instead"
    }
  }

  private var placeholder: String {
    switch scanning {
    case .verify: "40 digits"
    case .join: "Invite link"
    default: "Code"
    }
  }

  /// A request goes to the approval first, an invite link to the app as an opened link; any other
  /// text straight to `keys.unlock`.
  private func read(_ text: String) {
    guard state != .busy else { return }
    if scanning == .join {
      let link = text.trimmingCharacters(in: .whitespacesAndNewlines)
      guard let url = URL(string: link), Invitation.decode(url) != nil, let app = workspace.app else {
        state = .failed(Failure(message: "That isn't an invite link. Scan the code a member shows from Share."))
        return
      }
      dismiss()
      app.opened(url)
    } else if scanning == .add, MarkShape.decode(text) != nil {
      state = .idle
      request = text
    } else {
      submit(text)
    }
  }

  private func add(_ text: String) {
    guard state != .busy else { return }
    state = .busy
    Task {
      guard await Owner.confirm("Add a device to your account") else {
        state = .idle
        return
      }
      submit(text)
    }
  }

  private func submit(_ text: String) {
    state = .busy
    Task {
      if let failure = await workspace.unlocking(text) {
        state = .failed(failure)
      } else {
        dismiss()
      }
    }
  }
}

/// The approval: the new device's mark, what adding it gives it, one button.
private struct Approval: View {
  let workspace: Workspace
  let request: String
  let busy: Bool
  let failure: Failure?
  let add: () -> Void
  let cancel: () -> Void

  var body: some View {
    let names = workspace.ordered.map(\.name)
    VStack(alignment: .leading, spacing: 0) {
      DeviceMark(key: request, size: 52)
      Text("Add the new device?")
        .font(.title2.weight(.semibold)).foregroundStyle(Theme.contentPrimary)
        .padding(.top, Theme.spaceLg)
      Text("Check that this mark matches the one on its screen.")
        .font(.subheadline).foregroundStyle(Theme.contentSecondary)
        .padding(.top, Theme.spaceXs)
      VStack(alignment: .leading, spacing: 0) {
        if workspace.spaces.status == .exhausted, !names.isEmpty {
          line(names.count == 1 ? "Reads your space" : "Reads all \(names.count) spaces", Self.list(names))
        } else {
          line("Reads all your spaces", nil)
        }
        Divider().overlay(Theme.lineStandard).padding(.leading, Theme.spaceLg)
        line("Opens sealed notes", "The key stays on your devices")
      }
      .background(Theme.backgroundSecondary, in: RoundedRectangle(cornerRadius: Theme.cornerGroup, style: .continuous))
      .padding(.top, Theme.spaceXl)
      if let failure {
        VStack(alignment: .leading, spacing: Theme.spaceXs) {
          Text(failure.message).font(.footnote).foregroundStyle(Theme.contentError)
          if let detail = failure.detail { Details(code: detail) }
        }
        .padding(.top, Theme.spaceMd)
      }
      Spacer(minLength: Theme.spaceXl)
      Button(action: add) {
        if busy {
          ProgressView().tint(Theme.contentOnAccent)
        } else {
          Owner.label("Add")
        }
      }
      .buttonStyle(Ink())
      .disabled(busy)
      Button("Not Now", action: cancel).buttonStyle(Quiet()).padding(.top, Theme.spaceXs)
    }
    .padding(.horizontal, Theme.spaceXl)
    .padding(.top, Theme.spaceXl)
    .padding(.bottom, Theme.spaceSm)
  }

  private func line(_ title: String, _ detail: String?) -> some View {
    VStack(alignment: .leading, spacing: 2) {
      Text(title).font(.body).foregroundStyle(Theme.contentPrimary)
      if let detail { Text(detail).font(.subheadline).foregroundStyle(Theme.contentSecondary) }
    }
    .padding(.horizontal, Theme.spaceLg)
    .padding(.vertical, Theme.spaceMd)
    .frame(maxWidth: .infinity, alignment: .leading)
  }

  /// "Personal, Work and Journal".
  static func list(_ names: [String]) -> String {
    names.formatted(.list(type: .and))
  }
}
