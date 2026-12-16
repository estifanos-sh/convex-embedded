import XCTest

/// The system prompts a bench run meets on a fresh simulator, answered as a person would.
/// `xcodebuild test-without-building -only-testing:PasskeysUITests/Sheets/<test>` runs one; a
/// `TEST_RUNNER_<name>` variable reaches the test as `<name>`.
final class Sheets: XCTestCase {
  private let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")
  /// The labels of the buttons that accept a prompt, in every place iOS has put them.
  private let accepts = ["Turn On", "Allow", "Continue", "Save", "Sign In", "Use Passkey", "Add Passkey"]

  /// Whether this sheet's provider row was chosen, so the next tap goes on with it.
  private var chose = false

  override func setUp() { continueAfterFailure = false }

  /// Answers the passkey sheet the notes app raises (`NOTES_BUNDLE`), until its sign-in ends.
  func testAnswer() {
    let bundle = ProcessInfo.processInfo.environment["NOTES_BUNDLE"] ?? "TrestleInc.Embedded"
    let notes = XCUIApplication(bundleIdentifier: bundle)
    let deadline = Date().addingTimeInterval(120)
    var answered = false
    var shown = false
    // The sign-in form's buttons in the Swift and React Native apps, before and during the ceremony.
    let signIn = NSPredicate(format: "label IN %@", ["Sign in with passkey", "Create account", "I have a passkey"])
    // A tap while the sheet still slides in is lost, so the sheet is answered until the app, in
    // front with nothing left to answer, has left the sign-in form it showed: before the form the
    // app shows its restore screen, which no tap ends, and a system prompt's tap answers no sheet.
    while Date() < deadline {
      if tap(in: [springboard, notes]) {
        answered = true
        continue
      }
      if notes.descendants(matching: .any).matching(signIn).firstMatch.exists {
        shown = true
      } else if answered, shown, notes.state == .runningForeground {
        return
      }
    }
    XCTFail(
      !shown ? "the sign-in form never showed" : answered ? "the sign-in form stayed after the sheet" : "no passkey sheet appeared")
  }

  /// Taps `element` by the point it was at, from `app`'s root, which stays valid: an element tapped
  /// directly is resolved again after XCTest's interruption handling and can fail as "no longer
  /// valid", ending the test; a missed tap is retried by the loop that called this.
  private func press(_ element: XCUIElement, in app: XCUIApplication) {
    let frame = element.frame
    app.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: frame.midX, dy: frame.midY)).tap()
  }

  /// Taps what any of `apps` shows to go on: first the sheet's row for this provider, which a
  /// sign-in on a host with no identity store (a simulator) lists under "Other accounts", then the
  /// first accepting button.
  @discardableResult
  private func tap(in apps: [XCUIApplication]) -> Bool {
    let provider = NSPredicate(format: "label BEGINSWITH 'More from Passkeys'")
    let accepting = NSPredicate(format: "label IN %@", accepts)
    for app in apps {
      let row = app.descendants(matching: .any).matching(provider).firstMatch
      if !chose, row.exists, row.isHittable {
        press(row, in: app)
        chose = true
        return true
      }
      let button = app.descendants(matching: .button).matching(accepting).firstMatch
      if button.waitForExistence(timeout: 0.5), button.isHittable {
        press(button, in: app)
        return true
      }
    }
    return false
  }
}
