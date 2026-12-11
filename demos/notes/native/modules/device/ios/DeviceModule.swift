import CryptoKit
import ExpoModulesCore
import OSLog
import PhotosUI
import UIKit
import UniformTypeIdentifiers

private let NAME = "notes.name"
private let DRILL = Logger(subsystem: "dev.convex.embedded.notes", category: "drill")

private final class SigningKeyException: Exception {
  override var reason: String { "The signing key is not base64url." }
}

extension Data {
  init?(base64URL text: String) {
    var base64 = text.replacingOccurrences(of: "-", with: "+").replacingOccurrences(of: "_", with: "/")
    base64 += String(repeating: "=", count: (4 - base64.count % 4) % 4)
    self.init(base64Encoded: base64)
  }

  var base64URL: String {
    base64EncodedString()
      .replacingOccurrences(of: "+", with: "-")
      .replacingOccurrences(of: "/", with: "_")
      .replacingOccurrences(of: "=", with: "")
  }
}

public final class DeviceModule: Module {
  private var picking: Chooser?

  public func definition() -> ModuleDefinition {
    Name("NotesDevice")

    AsyncFunction("pick") { (promise: Promise) in
      guard let presenter = self.appContext?.utilities?.currentViewController() else {
        promise.reject("E_PICKER", "There is no screen to show the photo picker over.")
        return
      }
      var configuration = PHPickerConfiguration()
      configuration.filter = .images
      configuration.selectionLimit = 1
      let picker = PHPickerViewController(configuration: configuration)
      let picking = Chooser(promise: promise) { [weak self] in self?.picking = nil }
      self.picking = picking
      picker.delegate = picking
      presenter.present(picker, animated: true)
    }.runOnQueue(.main)

    Function("bytes") { (path: String) throws -> Data in
      try Data(contentsOf: URL(fileURLWithPath: path))
    }

    Function("copy") { (text: String) in
      UIPasteboard.general.string = text
    }

    // ES256 over `input` by the P-256 key whose scalar `key` holds, base64url: the JWS signature,
    // r and s, which WebCrypto writes in the browser and Hermes has no API for.
    Function("sign") { (input: String, key: String) throws -> String in
      guard let scalar = Data(base64URL: key) else { throw SigningKeyException() }
      let signer = try P256.Signing.PrivateKey(rawRepresentation: scalar)
      return try signer.signature(for: Data(input.utf8)).rawRepresentation.base64URL
    }

    Function("name") { () -> String? in
      UserDefaults.standard.string(forKey: NAME)
    }

    Function("remember") { (name: String?) in
      if let name { UserDefaults.standard.set(name, forKey: NAME) }
      else { UserDefaults.standard.removeObject(forKey: NAME) }
    }

    Function("drill") { () -> String? in
      let arguments = ProcessInfo.processInfo.arguments
      guard let at = arguments.firstIndex(of: "-drill"), at + 1 < arguments.count else { return nil }
      return arguments[at + 1]
    }

    Function("log") { (line: String) in
      DRILL.notice("\(line, privacy: .public)")
    }
  }
}

private final class Chooser: NSObject, PHPickerViewControllerDelegate {
  private let promise: Promise
  private let done: () -> Void

  init(promise: Promise, done: @escaping () -> Void) {
    self.promise = promise
    self.done = done
  }

  func picker(_ picker: PHPickerViewController, didFinishPicking results: [PHPickerResult]) {
    picker.dismiss(animated: true)
    guard let provider = results.first?.itemProvider else {
      promise.resolve(nil)
      done()
      return
    }
    let kept = provider.registeredTypeIdentifiers
      .compactMap { UTType($0) }
      .first { [UTType.jpeg, .png, .gif].contains($0) }
    provider.loadDataRepresentation(forTypeIdentifier: (kept ?? .image).identifier) { data, error in
      defer { self.done() }
      guard let data, let image = UIImage(data: data) else {
        self.promise.reject("E_PICKER", error?.localizedDescription ?? "The picked image could not be read.")
        return
      }
      let type = kept ?? .jpeg
      guard let bytes = kept == nil ? image.jpegData(compressionQuality: 0.9) : data else {
        self.promise.reject("E_PICKER", "The picked image could not be encoded.")
        return
      }
      let token = UUID().uuidString.lowercased()
      let ext = type.preferredFilenameExtension ?? "jpg"
      let file = FileManager.default.temporaryDirectory.appendingPathComponent("\(token).\(ext)")
      do {
        try bytes.write(to: file)
      } catch {
        self.promise.reject("E_PICKER", error.localizedDescription)
        return
      }
      self.promise.resolve([
        "uri": file.absoluteString,
        "path": file.path,
        "token": token,
        "name": (provider.suggestedName ?? "Image") + ".\(ext)",
        "contentType": type.preferredMIMEType ?? "image/jpeg",
        "width": Double(image.size.width * image.scale),
        "height": Double(image.size.height * image.scale),
      ])
    }
  }
}
