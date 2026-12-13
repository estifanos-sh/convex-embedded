import AuthenticationServices
import ExpoModulesCore
import OSLog
import PhotosUI
import UIKit
import UniformTypeIdentifiers

private let DRILL = Logger(subsystem: "dev.convex.embedded.notes", category: "drill")

public final class DeviceModule: Module {
  private var picking: Chooser?
  /// The sign-in field's AutoFill-assisted passkey request, while one is open.
  private var autofilling: AutoFill?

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

    Function("autofillAvailable") { () -> Bool in true }

    AsyncFunction("autofill") { (options: String, promise: Promise) in
      self.autofilling?.cancel()
      let parsed = (try? JSONSerialization.jsonObject(with: Data(options.utf8))) as? [String: Any]
      guard let rp = parsed?["rpId"] as? String, let challenge = AutoFill.bytes(parsed?["challenge"]) else {
        promise.reject("E_PASSKEY", "The deployment's passkey options are malformed.")
        return
      }
      let windows = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.flatMap(\.windows)
      guard let window = windows.first(where: \.isKeyWindow) else {
        promise.reject("E_PASSKEY", "There is no window to offer the passkey over.")
        return
      }
      let autofill = AutoFill(promise: promise, window: window)
      autofill.done = { [weak self, weak autofill] in
        if self?.autofilling === autofill { self?.autofilling = nil }
      }
      self.autofilling = autofill
      autofill.perform(rp: rp, challenge: challenge)
    }.runOnQueue(.main)

    AsyncFunction("cancelAutofill") {
      self.autofilling?.cancel()
    }.runOnQueue(.main)

    Function("bytes") { (path: String) throws -> Data in
      try Data(contentsOf: URL(fileURLWithPath: path))
    }

    Function("copy") { (text: String) in
      UIPasteboard.general.string = text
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

/// An AutoFill-assisted passkey assertion: the keyboard bar over the sign-in's username field
/// offers this app's passkeys, and the one chosen, after Face ID, answers the promise with its
/// WebAuthn JSON, as text. `cancel` ends it, rejecting with `E_ABORTED`.
private final class AutoFill: NSObject, ASAuthorizationControllerDelegate,
  ASAuthorizationControllerPresentationContextProviding
{
  private let promise: Promise
  private let window: UIWindow
  private var controller: ASAuthorizationController?
  var done: () -> Void = {}

  init(promise: Promise, window: UIWindow) {
    self.promise = promise
    self.window = window
  }

  func perform(rp: String, challenge: Data) {
    let provider = ASAuthorizationPlatformPublicKeyCredentialProvider(relyingPartyIdentifier: rp)
    let request = provider.createCredentialAssertionRequest(challenge: challenge)
    request.userVerificationPreference = .required
    let controller = ASAuthorizationController(authorizationRequests: [request])
    controller.delegate = self
    controller.presentationContextProvider = self
    self.controller = controller
    controller.performAutoFillAssistedRequests()
  }

  func cancel() {
    controller?.cancel()
  }

  func authorizationController(controller: ASAuthorizationController, didCompleteWithAuthorization authorization: ASAuthorization) {
    defer { done() }
    guard let used = authorization.credential as? ASAuthorizationPlatformPublicKeyCredentialAssertion else {
      promise.reject("E_PASSKEY", "The passkey was not used.")
      return
    }
    let id = Self.text(used.credentialID)
    var response: [String: Any] = [
      "clientDataJSON": Self.text(used.rawClientDataJSON),
      "authenticatorData": Self.text(used.rawAuthenticatorData),
      "signature": Self.text(used.signature),
    ]
    if let handle = used.userID, !handle.isEmpty { response["userHandle"] = Self.text(handle) }
    let answer: [String: Any] = ["id": id, "rawId": id, "type": "public-key", "response": response]
    guard let json = try? JSONSerialization.data(withJSONObject: answer) else {
      promise.reject("E_PASSKEY", "The passkey's answer could not be written.")
      return
    }
    promise.resolve(String(decoding: json, as: UTF8.self))
  }

  func authorizationController(controller: ASAuthorizationController, didCompleteWithError error: Error) {
    defer { done() }
    if (error as? ASAuthorizationError)?.code == .canceled {
      promise.reject("E_ABORTED", "The passkey request ended.")
    } else {
      promise.reject("E_PASSKEY", error.localizedDescription)
    }
  }

  func presentationAnchor(for controller: ASAuthorizationController) -> ASPresentationAnchor { window }

  /// Base64url without padding, as WebAuthn's JSON writes binary.
  static func text(_ data: Data) -> String {
    data.base64EncodedString().replacingOccurrences(of: "+", with: "-").replacingOccurrences(of: "/", with: "_")
      .replacingOccurrences(of: "=", with: "")
  }

  static func bytes(_ value: Any?) -> Data? {
    guard let text = value as? String else { return nil }
    var base = text.replacingOccurrences(of: "-", with: "+").replacingOccurrences(of: "_", with: "/")
    while base.count % 4 != 0 { base += "=" }
    return Data(base64Encoded: base)
  }
}
