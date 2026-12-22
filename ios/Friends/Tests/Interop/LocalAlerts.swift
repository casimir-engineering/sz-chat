import XCTest

final class LocalAlerts: XCTestCase {
  func testNotificationPrompt() {
    let app = XCUIApplication()
    app.launchArguments = [
      "-messageSounds", "NO", "-AppleLanguages", "(en)", "-AppleLocale", "en_US",
    ]
    app.launch()
    for label in ["Settings", "Notifications and sounds", "Allow notifications"] {
      let button = app.buttons[label].firstMatch
      guard button.waitForExistence(timeout: 10) else {
        XCTFail(label)
        return
      }
      if !button.isHittable { app.swipeUp() }
      button.tap()
    }
    let alert = XCUIApplication(bundleIdentifier: "com.apple.springboard").alerts.firstMatch
    guard alert.waitForExistence(timeout: 6),
      alert.staticTexts.matching(NSPredicate(format: "label CONTAINS[c] 'notifications'"))
        .firstMatch.exists
    else {
      XCTFail("Expected notification prompt")
      return
    }
    alert.buttons["Allow"].tap()
    XCTAssertTrue(alert.waitForNonExistence(timeout: 4))
  }
}
