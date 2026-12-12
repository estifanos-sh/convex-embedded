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

  /// Accepts the prompt that turns the provider on, which the container app raises once launched
  /// beside this test (`bench/p2p/provider.ts`). The app is not launched from here: under XCTest the
  /// request never answers, even once the provider is on.
  func testEnable() {
    let deadline = Date().addingTimeInterval(120)
    let prompt = springboard.buttons["Turn On"]
    while Date() < deadline {
      if prompt.waitForExistence(timeout: 0.5), prompt.isHittable {
        prompt.tap()
        return
      }
    }
    XCTFail("no prompt to turn the provider on\n\(springboard.debugDescription)")
  }

  /// Answers the passkey sheet the notes app raises (`NOTES_BUNDLE`), until its sign-in ends.
  func testAnswer() {
    let bundle = ProcessInfo.processInfo.environment["NOTES_BUNDLE"] ?? "TrestleInc.Embedded"
    let notes = XCUIApplication(bundleIdentifier: bundle)
    let deadline = Date().addingTimeInterval(120)
    var answered = false
    // The sign-in screen's one button, as it reads before and during the ceremony.
    let signIn = NSPredicate(format: "label IN %@", ["Continue with passkey", "Waiting for your passkey…"])
    // A tap while the sheet still slides in is lost, so the sheet is answered until the app leaves
    // its sign-in screen.
    while Date() < deadline {
      if tap(in: [springboard, notes]) { answered = true }
      if answered, !notes.descendants(matching: .any).matching(signIn).firstMatch.exists { return }
    }
    XCTFail(answered ? "the sign-in screen stayed after the sheet" : "no passkey sheet appeared")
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
