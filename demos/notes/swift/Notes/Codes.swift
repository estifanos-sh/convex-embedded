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

/// A code drawn large and soft: round dots, finder patterns as rounded squares in the accent, and
/// the app's glyph in the centre, which correction level Q reads through.
struct CodeView: View {
  let text: String
  var side: CGFloat = 224
  var glyph = true

  var body: some View {
    let modules = Modules(text)
    Canvas { context, size in
      guard let modules else { return }
      let unit = size.width / CGFloat(modules.size)
      let clear = glyph ? Int((CGFloat(modules.size) * 0.22).rounded(.up)) | 1 : 0
      let low = (modules.size - clear) / 2
      let ink = GraphicsContext.Shading.color(Theme.contentPrimary)
      for row in 0..<modules.size {
        for column in 0..<modules.size where modules.dark[row * modules.size + column] {
          if modules.finder(row, column) { continue }
          if clear > 0, (low..<(low + clear)).contains(row), (low..<(low + clear)).contains(column) { continue }
          let dot = CGRect(x: CGFloat(column) * unit, y: CGFloat(row) * unit, width: unit, height: unit)
            .insetBy(dx: unit * 0.08, dy: unit * 0.08)
          context.fill(Path(ellipseIn: dot), with: ink)
        }
      }
      let accent = GraphicsContext.Shading.color(Theme.accentBase)
      for (row, column) in [(0, 0), (0, modules.size - 7), (modules.size - 7, 0)] {
        let outer = CGRect(x: CGFloat(column) * unit, y: CGFloat(row) * unit, width: 7 * unit, height: 7 * unit)
        context.stroke(
          Path(roundedRect: outer.insetBy(dx: unit / 2, dy: unit / 2), cornerRadius: unit * 1.8), with: accent,
          lineWidth: unit)
        context.fill(Path(roundedRect: outer.insetBy(dx: 2 * unit, dy: 2 * unit), cornerRadius: unit), with: accent)
      }
    }
    .frame(width: side, height: side)
    .overlay {
      if glyph {
        Image(.space)
          .font(.system(size: side * 0.09, weight: .semibold))
          .foregroundStyle(Theme.contentOnAccent)
          .frame(width: side * 0.17, height: side * 0.17)
          .background(Theme.accentBase, in: RoundedRectangle(cornerRadius: side * 0.045, style: .continuous))
      }
    }
    .padding(Theme.spaceLg)
    .background(Theme.backgroundSecondary, in: RoundedRectangle(cornerRadius: Theme.radiusMedium, style: .continuous))
    .accessibilityLabel("Code")
  }
}

/// A code's text in mono, in the groups its kind writes it in.
struct CodeText: View {
  let text: String

  var body: some View {
    Text(text)
      .font(.system(size: Theme.sizeLabel, design: .monospaced))
      .foregroundStyle(Theme.contentSecondary)
      .multilineTextAlignment(.center)
      .textSelection(.enabled)
  }

  /// A fingerprint's 40 digits in groups of 5.
  static func digits(_ fingerprint: String) -> String {
    let bare = fingerprint.filter(\.isNumber)
    return stride(from: 0, to: bare.count, by: 5).map { start in
      let from = bare.index(bare.startIndex, offsetBy: start)
      return String(bare[from..<bare.index(from, offsetBy: min(5, bare.count - start))])
    }.joined(separator: " ")
  }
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
struct ScanSheet: View {
  let workspace: Workspace
  let scanning: Scanning
  @Environment(\.dismiss) private var dismiss
  @State private var typed = ""
  @State private var typing = !Scanner.available
  @State private var state = Progress.idle

  private enum Progress: Equatable {
    case idle, working, done
    case failed(String)
  }

  var body: some View {
    NavigationStack {
      VStack(spacing: Theme.spaceLg) {
        Text(prompt)
          .font(.figtree(Theme.sizeBody)).foregroundStyle(Theme.contentSecondary)
          .multilineTextAlignment(.center)
        if typing {
          TextField(placeholder, text: $typed, axis: .vertical)
            .font(.system(size: Theme.sizeText, design: .monospaced))
            .textInputAutocapitalization(.characters)
            .autocorrectionDisabled()
            .padding(Theme.spaceMd)
            .background(Theme.backgroundInset, in: RoundedRectangle(cornerRadius: Theme.radiusSmall, style: .continuous))
          Button("Continue") { submit(typed) }
            .buttonStyle(.borderedProminent)
            .disabled(typed.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || state == .working)
        } else {
          Scanner { text in submit(text) }
            .clipShape(RoundedRectangle(cornerRadius: Theme.radiusMedium, style: .continuous))
            .frame(maxHeight: 420)
        }
        switch state {
        case .idle: EmptyView()
        case .working:
          HStack(spacing: Theme.spaceSm) {
            ProgressView()
            Text(scanning == .add ? "Adding…" : "Checking…").font(.figtree(Theme.sizeFootnote))
          }
        case .done:
          Label(done, systemImage: "checkmark.circle.fill")
            .font(.figtree(Theme.sizeLabel, .medium)).foregroundStyle(Theme.statusSynced)
        case .failed(let message):
          ErrorBanner(message: message) { state = .idle }
        }
        Spacer(minLength: 0)
        if Scanner.available {
          Button(typing ? "Scan instead" : "Type code") { typing.toggle() }
            .font(.figtree(Theme.sizeLabel, .medium))
        }
      }
      .padding(Theme.spaceXl)
      .background(Theme.backgroundPrimary)
      .navigationTitle(title)
      .navigationBarTitleDisplayMode(.inline)
      .toolbar {
        ToolbarItem(placement: .cancellationAction) { Button("Done") { dismiss() } }
      }
    }
    .presentationDetents([.large])
    .presentationDragIndicator(.visible)
  }

  private var title: String {
    switch scanning {
    case .unlock: "Unlock this device"
    case .add: "Add a device"
    case .verify: "Verify"
    }
  }

  private var prompt: String {
    switch scanning {
    case .unlock: "Scan the code your other device shows, or type it. A recovery code works too."
    case .add: "Point the camera at the code on your new device."
    case .verify: "Scan the code on their phone. It confirms you are sharing with them, not someone posing as them."
    }
  }

  private var placeholder: String {
    switch scanning {
    case .verify: "40 digits"
    default: "Code"
    }
  }

  private var done: String {
    switch scanning {
    case .unlock: "Unlocked"
    case .add: "Added"
    case .verify: "Verified"
    }
  }

  private func submit(_ text: String) {
    guard state != .working else { return }
    state = .working
    Task {
      if let failure = await workspace.unlock(text) {
        state = .failed(failure)
      } else {
        state = .done
        dismiss()
      }
    }
  }
}
