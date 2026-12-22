import XCTest

final class ChatKeyboardUITests: XCTestCase {
    func testKeyboardRemainsVisibleAfterSending() throws {
        #if !targetEnvironment(simulator)
        throw XCTSkip("Disposable simulator fixture only")
        #endif
        continueAfterFailure = false
        let app = XCUIApplication(bundleIdentifier: "app.shenzhen.messenger.keyboard-fixture")
        app.launchArguments = ["-AppleLanguages", "(en)", "-AppleLocale", "en_US"]
        app.launch()
        XCTAssertTrue(app.staticTexts["Earlier message 120"].waitForExistence(timeout: 10))
        let textView = app.textViews.firstMatch
        let composer = textView.exists ? textView : app.textFields["Message"].firstMatch
        XCTAssertTrue(composer.waitForExistence(timeout: 5))
        composer.tap()
        let keyboard = app.keyboards.firstMatch
        XCTAssertTrue(keyboard.waitForExistence(timeout: 5))
        let last = app.staticTexts["Earlier message 120"].firstMatch
        let settled = XCTNSPredicateExpectation(predicate: NSPredicate { _, _ in
            last.isHittable && last.frame.maxY <= composer.frame.minY
        }, object: nil)
        XCTAssertEqual(XCTWaiter.wait(for: [settled], timeout: 4), .completed, "Keyboard covered the last message")
        let message = "Keyboard stays open"
        composer.typeText(message)
        let send = app.buttons["Send"].firstMatch
        XCTAssertTrue(send.waitForExistence(timeout: 5))
        saveScreenshot("Before send", app)
        send.tap()

        let bubble = app.staticTexts[message].firstMatch
        XCTAssertTrue(bubble.waitForExistence(timeout: 5))
        let visible = XCTNSPredicateExpectation(predicate: NSPredicate { _, _ in
            bubble.isHittable && bubble.frame.maxY <= composer.frame.minY && bubble.frame.minY >= app.frame.minY
        }, object: nil)
        XCTAssertEqual(XCTWaiter.wait(for: [visible], timeout: 5), .completed, "The bubble must be above the composer")
        XCTAssertTrue(keyboard.exists, "The software keyboard must remain visible after acknowledgment")
        XCTAssertNotEqual(composer.value as? String, message, "The acknowledged draft must be clear")
        saveScreenshot("After acknowledgment", app)
    }

    private func saveScreenshot(_ name: String, _ app: XCUIApplication) {
        let attachment = XCTAttachment(screenshot: app.screenshot())
        attachment.name = name
        attachment.lifetime = .keepAlways
        add(attachment)
    }
}
