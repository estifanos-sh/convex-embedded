import SwiftUI
import UIKit

/// The sign-in's mosaic, as `demos/notes/lib/mosaic.ts` draws it: a smooth warm field of the app
/// icon's orange with amber, gold and brick red, sampled one color per tile into an image one pixel
/// a tile, scaled up without smoothing to fill the view in whole tiles, with gutters in the page
/// background drawn between them. It drifts slowly and holds still under Reduce Motion.
struct Mosaic: View {
  /// A tile's side, `Mosaic.phone` or `Mosaic.wide`.
  let tile: CGFloat
  @Environment(\.colorScheme) private var scheme
  @Environment(\.accessibilityReduceMotion) private var still

  static let phone: CGFloat = 22
  static let wide: CGFloat = 30
  /// The narrowest screen that sets the form beside the mosaic, when it is wider than tall.
  nonisolated static let beside: CGFloat = 768

  private struct Blob {
    let x: Double
    let y: Double
    let radius: Double
    let color: UIColor
  }

  private static let blobs = [
    Blob(x: 0.2, y: 0.15, radius: 0.3, color: Theme.UI.mosaicEmber),
    Blob(x: 0.85, y: 0.2, radius: 0.28, color: Theme.UI.mosaicAmber),
    Blob(x: 0.6, y: 0.45, radius: 0.22, color: Theme.UI.mosaicBrick),
    Blob(x: 0.25, y: 0.7, radius: 0.26, color: Theme.UI.mosaicGold),
    Blob(x: 0.85, y: 0.85, radius: 0.3, color: Theme.UI.mosaicFlame),
    Blob(x: 0.45, y: 0.95, radius: 0.24, color: Theme.UI.mosaicOchre),
    Blob(x: 0.05, y: 0.45, radius: 0.22, color: Theme.UI.mosaicSand),
  ]

  var body: some View {
    TimelineView(.animation(minimumInterval: 0.12, paused: still)) { timeline in
      Canvas { context, size in
        let cols = max(1, Int((size.width / tile).rounded()))
        let rows = max(1, Int((size.height / tile).rounded()))
        let width = size.width / CGFloat(cols)
        let height = size.height / CGFloat(rows)
        let time = still ? 0 : timeline.date.timeIntervalSinceReferenceDate * 1000
        guard let image = Self.image(cols: cols, rows: rows, time: time, scheme: scheme) else { return }
        context.draw(Image(decorative: image, scale: 1).interpolation(.none), in: CGRect(origin: .zero, size: size))
        let gutter = max(2, (tile / 16).rounded())
        var gutters = Path()
        for col in 1..<max(2, cols) { gutters.addRect(CGRect(x: CGFloat(col) * width - gutter / 2, y: 0, width: gutter, height: size.height)) }
        for row in 1..<max(2, rows) { gutters.addRect(CGRect(x: 0, y: CGFloat(row) * height - gutter / 2, width: size.width, height: gutter)) }
        context.fill(gutters, with: .color(Theme.backgroundPrimary))
      }
    }
    .accessibilityHidden(true)
  }

  /// The field's `cols` by `rows` tiles at `time` milliseconds, one pixel a tile.
  private static func image(cols: Int, rows: Int, time: Double, scheme: ColorScheme) -> CGImage? {
    let traits = UITraitCollection(userInterfaceStyle: scheme == .dark ? .dark : .light)
    let colors = blobs.map { blob in
      var red: CGFloat = 0, green: CGFloat = 0, blue: CGFloat = 0, alpha: CGFloat = 0
      blob.color.resolvedColor(with: traits).getRed(&red, green: &green, blue: &blue, alpha: &alpha)
      return [Double(red), Double(green), Double(blue)]
    }
    let centres = blobs.enumerated().map { at, blob in
      (blob.x + 0.08 * sin(time * 0.00021 + Double(at) * 1.7), blob.y + 0.08 * cos(time * 0.00017 + Double(at) * 2.3))
    }
    var bytes = [UInt8](repeating: 255, count: cols * rows * 4)
    for y in 0..<rows {
      for x in 0..<cols {
        var sum = [0.0, 0.0, 0.0]
        var total = 0.0
        for (at, blob) in blobs.enumerated() {
          let dx = (Double(x) + 0.5) / Double(cols) - centres[at].0
          let dy = (Double(y) + 0.5) / Double(rows) - centres[at].1
          let d = (dx * dx + dy * dy).squareRoot() / blob.radius
          let weight = exp(-d * d * 1.6) + 0.01
          for c in 0..<3 { sum[c] += colors[at][c] * weight }
          total += weight
        }
        let k = (y * cols + x) * 4
        for c in 0..<3 { bytes[k + c] = UInt8(max(0, min(255, (sum[c] / total * 255).rounded()))) }
      }
    }
    guard let provider = CGDataProvider(data: Data(bytes) as CFData), let space = CGColorSpace(name: CGColorSpace.sRGB) else {
      return nil
    }
    return CGImage(
      width: cols, height: rows, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: cols * 4, space: space,
      bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.noneSkipLast.rawValue), provider: provider, decode: nil,
      shouldInterpolate: false, intent: .defaultIntent)
  }
}
