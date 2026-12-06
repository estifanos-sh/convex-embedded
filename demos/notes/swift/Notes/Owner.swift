import LocalAuthentication
import SwiftUI

/// The device owner's own authentication, as the system offers it: Face ID, Touch ID or the
/// passcode. A device with none set up asks nothing.
enum Owner {
  /// The approving button's words: "Add with Face ID", or "Add" where no biometric is enrolled.
  @ViewBuilder static func label(_ verb: String) -> some View {
    if let (name, symbol) = biometric {
      Label("\(verb) with \(name)", systemImage: symbol)
    } else {
      Text(verb)
    }
  }

  private static var biometric: (String, String)? {
    let context = LAContext()
    guard context.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: nil) else { return nil }
    return switch context.biometryType {
    case .faceID: ("Face ID", "faceid")
    case .touchID: ("Touch ID", "touchid")
    case .opticID: ("Optic ID", "opticid")
    default: nil
    }
  }

  static func confirm(_ reason: String) async -> Bool {
    let context = LAContext()
    guard context.canEvaluatePolicy(.deviceOwnerAuthentication, error: nil) else { return true }
    return (try? await context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: reason)) ?? false
  }
}
