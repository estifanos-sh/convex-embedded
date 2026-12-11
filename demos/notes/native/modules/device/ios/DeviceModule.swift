import ExpoModulesCore
import OSLog
import PhotosUI
import UIKit
import UniformTypeIdentifiers

private let DRILL = Logger(subsystem: "dev.convex.embedded.notes", category: "drill")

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
