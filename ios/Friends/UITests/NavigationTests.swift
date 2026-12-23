import XCTest

final class NavigationTests: XCTestCase {
    private let app = XCUIApplication()

    override func setUp() {
        continueAfterFailure = false
        #if targetEnvironment(simulator)
        app.launchArguments = ["-noDiscovery", "-AppleLanguages", "(en)", "-AppleLocale", "en_US"]
        app.launch()
        #endif
    }

    private func tap(_ name: String) {
        let button = app.buttons[name].firstMatch
        XCTAssertTrue(button.waitForExistence(timeout: 10), "Missing \(name)")
        if !button.isHittable { app.swipeUp() }
        button.tap()
    }

    private func back() {
        app.navigationBars.buttons.element(boundBy: 0).tap()
    }

    func testSettingsAndNewChat() throws {
        #if !targetEnvironment(simulator)
        throw XCTSkip("Disposable simulator only")
        #endif
        XCTAssertTrue(app.navigationBars["Chats"].waitForExistence(timeout: 10))
        tap("Settings")
        XCTAssertTrue(app.navigationBars["Settings"].waitForExistence(timeout: 5))
        tap("My QR code")
        XCTAssertTrue(app.navigationBars["My QR code"].waitForExistence(timeout: 5))
        back()
        tap("Devices")
        XCTAssertTrue(app.buttons["Link a device"].waitForExistence(timeout: 5))
        back()
        tap("Appearance")
        for mode in ["Night", "Day", "Sunset", "System"] { tap(mode) }
        back()
        tap("Notifications and sounds")
        XCTAssertTrue(app.switches["Ring while locked"].waitForExistence(timeout: 4))
        let enabled = app.switches["Message notifications"].firstMatch
        XCTAssertTrue(enabled.exists && enabled.isEnabled)
        XCTAssertTrue(app.buttons["Allow notifications"].exists)
        back()
        back()
        tap("New chat")
        tap("Add friends")
        XCTAssertTrue(app.textFields["Friends ID"].waitForExistence(timeout: 5))
        XCTAssertTrue(app.buttons["Scan Friends ID"].exists)
        XCTAssertTrue(app.buttons["Import image"].exists)
        back()
        tap("Use an existing profile")
        XCTAssertTrue(app.textFields.firstMatch.waitForExistence(timeout: 5))
    }

    func testBluetoothRelayPreferences() throws {
        #if !targetEnvironment(simulator)
        throw XCTSkip("Disposable simulator only")
        #endif
        func open() {
            XCTAssertTrue(app.navigationBars["Chats"].waitForExistence(timeout: 10))
            tap("Settings")
            tap("Bluetooth relays")
            XCTAssertTrue(app.switches["BitChat"].firstMatch.waitForExistence(timeout: 5))
        }
        func shows(_ name: String, _ value: String) -> XCUIElement {
            let button = app.buttons.matching(NSPredicate(format: "label CONTAINS %@", name)).firstMatch
            XCTAssertTrue(button.label.contains(value) || button.value as? String == value)
            return button
        }
        open()
        let toggle = app.switches["BitChat"].firstMatch
        XCTAssertEqual(toggle.value as? String, "1")
        XCTAssertEqual(app.switches["SZ Chat"].firstMatch.value as? String, "1")
        _ = shows("SZ Chat pictures", "64 KiB")
        _ = shows("Data per hour", "1 MiB")
        toggle.coordinate(withNormalizedOffset: CGVector(dx: 0.93, dy: 0.5)).tap()
        XCTAssertEqual(toggle.value as? String, "0")
        shows("Maximum hops", "4").tap()
        tap("5")
        _ = shows("Maximum hops", "5")
        app.terminate()
        app.launch()
        open()
        XCTAssertEqual(toggle.value as? String, "0")
        toggle.coordinate(withNormalizedOffset: CGVector(dx: 0.93, dy: 0.5)).tap()
        shows("Maximum hops", "5").tap()
        tap("4")
        XCTAssertEqual(toggle.value as? String, "1")
        _ = shows("Maximum hops", "4")
    }
}
