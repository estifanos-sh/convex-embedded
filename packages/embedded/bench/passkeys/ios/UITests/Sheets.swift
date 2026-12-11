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

  /// Launches the container app and turns the provider on: no person is needed on a fresh simulator.
  func testEnable() {
    let app = XCUIApplication(bundleIdentifier: "dev.convex.embedded.passkeys")
    app.launch()
    let state = app.staticTexts["state"]
    let on = NSPredicate(format: "label BEGINSWITH 'on'")
    let deadline = Date().addingTimeInterval(120)
    while Date() < deadline {
      if on.evaluate(with: state) { return }
      tap(in: [springboard, app])
    }
    XCTFail("the provider never turned on: \(state.label)\n\(app.debugDescription)\n\(springboard.debugDescription)")
  }

  /// Answers the passkey sheet the notes app raises (`NOTES_BUNDLE`), until its sign-in ends.
  func testAnswer() {
    let bundle = ProcessInfo.processInfo.environment["NOTES_BUNDLE"] ?? "TrestleInc.Embedded"
    let notes = XCUIApplication(bundleIdentifier: bundle)
    let deadline = Date().addingTimeInterval(120)
    var answered = false
    // A tap while the sheet still slides in is lost, so the sheet is answered until the app leaves
    // its sign-in screen.
    while Date() < deadline {
      if tap(in: [springboard, notes]) { answered = true }
      if answered, !notes.staticTexts["Sign in"].exists { return }
    }
    XCTFail(answered ? "the sign-in screen stayed after the sheet" : "no passkey sheet appeared")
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
        row.tap()
        chose = true
        return true
      }
      let button = app.descendants(matching: .button).matching(accepting).firstMatch
      if button.waitForExistence(timeout: 0.5), button.isHittable {
        button.tap()
        return true
      }
    }
    return false
  }
}
