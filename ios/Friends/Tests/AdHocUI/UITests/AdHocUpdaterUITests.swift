import XCTest

final class AdHocUpdaterUITests: XCTestCase {
    @MainActor
    func testUpdateInterceptsExpectedHttpsHandoff() throws {
        let app = XCUIApplication()
        app.launch()

        let row = app.descendants(matching: .any)
            .matching(identifier: "adhocAppUpdatesRow").firstMatch
        XCTAssertTrue(row.waitForExistence(timeout: 8), "App updates row should be visible")
        row.tap()

        let check = app.buttons["Check for updates"]
        XCTAssertTrue(check.waitForExistence(timeout: 8), "Fixture settings should show Check for updates")
        let installedVersion = app.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", "0.5.0 (23)")).firstMatch
        let availableVersion = app.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", "0.5.1 (24)")).firstMatch
        XCTAssertTrue(installedVersion.exists, "Installed version label and value should be visible")
        XCTAssertTrue(availableVersion.exists, "Available version label and value should be visible")

        check.tap()
        let update = app.buttons["Update now"]
        XCTAssertTrue(update.waitForExistence(timeout: 8), "Fixture release should be available")
        update.tap()

        let handoff = app.staticTexts.matching(identifier: "capturedHandoffURL").firstMatch
        XCTAssertTrue(handoff.waitForExistence(timeout: 8), "The openURL override should capture the installer URL")
        let expected = "https://friends.meerkat.orgabots.com/sz-chat/ios/" +
            String(repeating: "a", count: 64) + "/24/" + String(repeating: "b", count: 64) + "/index.html"
        XCTAssertEqual(handoff.label, expected)
        XCTAssertEqual(URL(string: handoff.label)?.scheme, "https")
    }
}
