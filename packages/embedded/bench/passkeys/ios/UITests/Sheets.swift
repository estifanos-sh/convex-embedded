import XCTest

/// The system prompts a bench run meets on a fresh simulator, answered as a person would.
/// `xcodebuild test-without-building -only-testing:PasskeysUITests/Sheets/<test>` runs one; a
/// `TEST_RUNNER_<name>` variable reaches the test as `<name>`.
final class Sheets: XCTestCase {
  private let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")
  /// The labels of the buttons that accept a prompt, in every place iOS has put them.
  private let accepts = ["Allow", "Continue", "Save", "Sign In", "Use Passkey", "Add Passkey"]

  override func setUp() { continueAfterFailure = false }

  /// Answers the passkey sheet the notes app raises (`NOTES_BUNDLE`) for as long as it runs: the
  /// harness cancels the test once the provider has completed the sign-up, and holds its hang guard
  /// (`bench/p2p/provider.ts`). Neither app's screens tell a sheet still showing from one answered,
  /// and a tap while the sheet still slides in is lost, so every pass taps what shows.
  func testAnswer() {
    let bundle = ProcessInfo.processInfo.environment["NOTES_BUNDLE"] ?? "TrestleInc.Embedded"
    let apps = [springboard, XCUIApplication(bundleIdentifier: bundle)]
    while true { tap(in: apps) }
  }

  /// Taps `element` by the point it was at, from `app`'s root, which stays valid: an element tapped
  /// directly is resolved again after XCTest's interruption handling and can fail as "no longer
  /// valid", ending the test; a missed tap is retried by the loop that called this.
  private func press(_ element: XCUIElement, in app: XCUIApplication) {
    let frame = element.frame
    app.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: frame.midX, dy: frame.midY)).tap()
  }

  /// Taps what any of `apps` shows to go on: an accepting button where one shows, else the sheet's
  /// row for this provider, which a sign-up on a simulator lists under "Other accounts". A row that
  /// stays beside the button it opened never holds the button back.
  private func tap(in apps: [XCUIApplication]) {
    let provider = NSPredicate(format: "label BEGINSWITH 'More from Passkeys'")
    let accepting = NSPredicate(format: "label IN %@", accepts)
    for app in apps {
      let button = app.descendants(matching: .button).matching(accepting).firstMatch
      if button.waitForExistence(timeout: 0.5), button.isHittable { return press(button, in: app) }
    }
    for app in apps {
      let row = app.descendants(matching: .any).matching(provider).firstMatch
      if row.exists, row.isHittable { return press(row, in: app) }
    }
  }
}
