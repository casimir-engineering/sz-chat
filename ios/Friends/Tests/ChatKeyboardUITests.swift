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

    func testGroupSearchAcrossPages() throws {
        #if !targetEnvironment(simulator)
        throw XCTSkip("Disposable simulator fixture only")
        #endif
        continueAfterFailure = false
        let app = XCUIApplication(bundleIdentifier: "app.shenzhen.messenger.keyboard-fixture")
        app.launchArguments = ["-AppleLanguages", "(en)", "-AppleLocale", "en_US", "-group-history"]
        app.launch()
        let latest = app.staticTexts["Group message 560"].firstMatch
        XCTAssertTrue(latest.waitForExistence(timeout: 10))
        app.buttons["Search this chat"].firstMatch.tap()
        let field = app.searchFields.firstMatch
        XCTAssertTrue(field.waitForExistence(timeout: 5))
        field.tap()
        field.typeText("observatory")
        let hit = app.buttons.matching(NSPredicate(format:"label CONTAINS 'Observatory meeting'")).firstMatch
        XCTAssertTrue(hit.waitForExistence(timeout: 6))
        hit.tap()
        let backToLatest = app.buttons["Return to latest"].firstMatch
        XCTAssertTrue(backToLatest.waitForExistence(timeout: 6))
        let message = app.staticTexts["Observatory meeting"].firstMatch
        let visible = XCTNSPredicateExpectation(predicate: NSPredicate { _, _ in
            message.exists && message.isHittable && message.frame.maxY < backToLatest.frame.minY
                && abs(message.frame.midY - app.frame.midY) < app.frame.height * 0.22
        }, object: nil)
        XCTAssertEqual(XCTWaiter.wait(for: [visible], timeout: 5), .completed, "Selected bubble must be centered")
        message.press(forDuration: 0.8)
        let info = app.buttons["Info"].firstMatch
        XCTAssertTrue(info.waitForExistence(timeout: 4))
        info.tap()
        XCTAssertTrue(app.navigationBars["Message info"].waitForExistence(timeout: 4))
        let route = app.staticTexts.matching(NSPredicate(format:"label CONTAINS 'Bluetooth'")).firstMatch
        let hops = app.staticTexts.matching(NSPredicate(format:"label CONTAINS '3' AND label CONTAINS 'Hops'")).firstMatch
        XCTAssertTrue(route.waitForExistence(timeout: 4))
        XCTAssertTrue(hops.exists || app.staticTexts["3"].exists)
        XCTAssertFalse(app.staticTexts["Hidden node"].exists)
        app.buttons["Done"].firstMatch.tap()
        backToLatest.tap()
        XCTAssertTrue(latest.waitForExistence(timeout: 6))
        XCTAssertTrue(latest.isHittable)
        XCTAssertFalse(backToLatest.exists)
    }

    func testForwardedGroupRoutes() throws {
        #if !targetEnvironment(simulator)
        throw XCTSkip("Disposable simulator fixture only")
        #endif
        continueAfterFailure = false
        let app = XCUIApplication(bundleIdentifier: "app.shenzhen.messenger.keyboard-fixture")
        app.launchArguments = ["-AppleLanguages", "(en)", "-AppleLocale", "en_US", "-group-history", "-group-routes"]
        app.launch()
        for (label, route, hops) in [(559, "Bluetooth → Local network", "2"), (557, "Unknown → Local network", "Unknown")] {
            let bubble = app.staticTexts["Group message \(label)"].firstMatch
            XCTAssertTrue(bubble.waitForExistence(timeout: 8))
            bubble.press(forDuration: 0.8)
            let info = app.buttons["Info"].firstMatch
            XCTAssertTrue(info.waitForExistence(timeout: 4))
            info.tap()
            XCTAssertTrue(app.navigationBars["Message info"].waitForExistence(timeout: 4))
            let path = app.staticTexts.matching(NSPredicate(format:"label CONTAINS %@", route)).firstMatch
            XCTAssertTrue(path.waitForExistence(timeout: 4))
            let count = app.staticTexts.matching(NSPredicate(format:"label CONTAINS 'Hops' AND label CONTAINS %@",hops)).firstMatch
            XCTAssertTrue(count.exists || app.staticTexts[hops].exists)
            var bottom = path.frame.maxY
            for name in ["Ada", "Author", "Bo", "TCP · 127.0.0.1:4444", "You", String(repeating:"cc10",count:16)] {
                let value = app.staticTexts[name].firstMatch
                XCTAssertTrue(value.exists && value.isHittable, name)
                XCTAssertGreaterThan(value.frame.minY, bottom)
                XCTAssertLessThan(value.frame.maxY, app.frame.maxY)
                bottom = value.frame.maxY
            }
            app.buttons["Done"].firstMatch.tap()
        }
    }

    private func saveScreenshot(_ name: String, _ app: XCUIApplication) {
        let attachment = XCTAttachment(screenshot: app.screenshot())
        attachment.name = name
        attachment.lifetime = .keepAlways
        add(attachment)
    }
}
