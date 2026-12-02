import SwiftUI
import UIKit

/// Figtree, bundled from `demos/notes/lib/fonts` and registered by the Info.plist's `UIAppFonts`, in
/// the four weights the theme uses.
enum Figtree {
  static func face(_ weight: UIFont.Weight) -> String {
    switch weight {
    case .bold, .heavy, .black: "Figtree-Bold"
    case .semibold: "Figtree-SemiBold"
    case .medium: "Figtree-Medium"
    default: "Figtree-Regular"
    }
  }

  /// Figtree at `size`, scaled with Dynamic Type as the system font of `style` scales.
  static func font(_ size: CGFloat, _ weight: UIFont.Weight = .regular, _ style: UIFont.TextStyle = .body) -> UIFont {
    let font = UIFont(name: face(weight), size: size) ?? .systemFont(ofSize: size, weight: weight)
    return UIFontMetrics(forTextStyle: style).scaledFont(for: font)
  }
}

extension Font {
  static func figtree(_ size: CGFloat, _ weight: Font.Weight = .regular) -> Font {
    let face: UIFont.Weight =
      switch weight {
      case .bold, .heavy, .black: .bold
      case .semibold: .semibold
      case .medium: .medium
      default: .regular
      }
    return .custom(Figtree.face(face), size: size)
  }
}
