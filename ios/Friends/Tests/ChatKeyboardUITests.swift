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
        XCTAssertFalse(app.staticTexts["Message info excludes names and addresses."].exists)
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
        for label in [559, 557] {
            let bubble = app.staticTexts["Group message \(label)"].firstMatch
            XCTAssertTrue(bubble.waitForExistence(timeout: 8))
            bubble.press(forDuration: 0.8)
            let info = app.buttons["Info"].firstMatch
            XCTAssertTrue(info.waitForExistence(timeout: 4))
            info.tap()
            XCTAssertTrue(app.navigationBars["Message info"].waitForExistence(timeout: 4))
            let labels = app.staticTexts
            for text in ["Final link", "Local network", "Hops", "Unknown", "Message info excludes names and addresses."] {
                let value = labels.matching(NSPredicate(format:"label CONTAINS %@", text)).firstMatch
                XCTAssertTrue(value.waitForExistence(timeout: 4), text)
            }
            for text in ["PrivateSender", "192.0.2.5", "cc10", "Bluetooth", "Nodes", "→"] {
                XCTAssertFalse(labels.matching(NSPredicate(format:"label CONTAINS %@", text)).firstMatch.exists, text)
            }
            XCTAssertFalse(app.buttons["More nodes"].exists)
            XCTAssertFalse(app.buttons["Previous page"].exists)
            app.buttons["Done"].firstMatch.tap()
        }
    }

    func testAssistantReviewAndUndo() throws {
        #if !targetEnvironment(simulator)
        throw XCTSkip("Disposable simulator fixture only")
        #endif
        continueAfterFailure = false
        let app = XCUIApplication(bundleIdentifier: "app.shenzhen.messenger.keyboard-fixture")
        app.launchArguments = ["-AppleLanguages", "(en)", "-AppleLocale", "en_US", "-organizer"]
        app.launch()
        func tap(_ title: String) {
            let button = app.buttons[title].firstMatch
            XCTAssertTrue(button.waitForExistence(timeout:6),title)
            button.tap()
        }
        tap("Edit")
        tap("Select chats")
        for name in ["Ari","Night sky"] {
            let chat = app.buttons.matching(NSPredicate(format:"label CONTAINS %@",name)).firstMatch
            XCTAssertTrue(chat.waitForExistence(timeout:5))
            chat.tap()
        }
        tap("Assistant")
        let text = app.textViews.firstMatch
        let field = text.exists ? text : app.textFields["Message"].firstMatch
        XCTAssertTrue(field.waitForExistence(timeout:5))
        field.tap()
        field.typeText("Organize these")
        tap("Review message")
        XCTAssertTrue(app.staticTexts["Chat 1"].waitForExistence(timeout:4))
        XCTAssertFalse(app.staticTexts["Private note"].exists)
        XCTAssertFalse(app.staticTexts["Ari"].exists)
        tap("Show names on this device")
        for name in ["Ari","Night sky"] {
            XCTAssertTrue(app.staticTexts[name + " · Name not sent"].waitForExistence(timeout:4))
        }
        XCTAssertFalse(app.staticTexts["Private note"].exists)
        XCTAssertFalse(app.staticTexts["Private group excerpt"].exists)
        tap("Send")
        XCTAssertTrue(app.staticTexts["Needs your input"].waitForExistence(timeout:8))
        let proposal = app.staticTexts.matching(NSPredicate(format:"label CONTAINS 'Research' AND label CONTAINS 'Ari'")).firstMatch
        XCTAssertTrue(proposal.exists)
        tap("Apply")
        XCTAssertTrue(app.staticTexts["Changes applied"].waitForExistence(timeout:4))
        tap("Undo all assistant changes")
        tap("Undo all changes")
        XCTAssertTrue(app.staticTexts["Changes undone"].waitForExistence(timeout:4))
    }

    func testPrivateImageScan() throws {
        #if !targetEnvironment(simulator)
        throw XCTSkip("Disposable simulator fixture only")
        #endif
        continueAfterFailure = false
        let app = XCUIApplication(bundleIdentifier:"app.shenzhen.messenger.keyboard-fixture")
        app.launchArguments = ["-AppleLanguages","(en)","-AppleLocale","en_US","-image-scan"]
        app.launch()
        func tap(_ label: String) {
            let button = app.buttons[label].firstMatch
            XCTAssertTrue(button.waitForExistence(timeout:15),label)
            button.tap()
        }
        XCTAssertTrue(app.buttons["Open photo"].waitForExistence(timeout:6))
        app.buttons["Open photo"].tap()
        XCTAssertTrue(app.buttons["Text & QR"].waitForExistence(timeout:8))
        let photo = app.images["Photo"].firstMatch
        XCTAssertTrue(photo.waitForExistence(timeout:6))
        XCTAssertGreaterThan(photo.frame.width,photo.frame.height, "EXIF rotation should show the landscape photo upright")
        photo.doubleTap()
        XCTAssertEqual(photo.value as? String,"250%")
        photo.tap()
        XCTAssertTrue(app.buttons["Text & QR"].waitForNonExistence(timeout:3))
        XCTAssertEqual(photo.value as? String,"250%")
        photo.tap()
        XCTAssertTrue(app.buttons["Text & QR"].waitForExistence(timeout:3))
        XCTAssertEqual(photo.value as? String,"250%")
        photo.doubleTap()
        XCTAssertEqual(photo.value as? String,"100%")
        tap("Text & QR")
        let text = app.textViews.matching(NSPredicate(format:"value == 'GARDEN TICKETS'")).firstMatch
        XCTAssertTrue(text.waitForExistence(timeout:18))
        tap("Copy QR code 1")
        XCTAssertTrue(app.staticTexts["Copied for 1 minute"].waitForExistence(timeout:5))
        tap("Copy QR code 2")
        tap("Copy all text")
        let feedback = app.staticTexts["Copied for 1 minute"]
        XCTAssertTrue(feedback.waitForExistence(timeout:5))
        XCTAssertTrue(feedback.waitForNonExistence(timeout:4))
        text.coordinate(withNormalizedOffset:CGVector(dx:0.1,dy:0.5)).press(forDuration:1)
        let selectedCopy = app.descendants(matching:.any).matching(NSPredicate(format:"label == 'Copy'")).firstMatch
        XCTAssertTrue(selectedCopy.waitForExistence(timeout:4))
        selectedCopy.tap()
        XCTAssertTrue(feedback.waitForExistence(timeout:5))
        tap("Done")
        XCTAssertTrue(app.buttons["Text & QR"].waitForExistence(timeout:5))
    }

    func testImageWithoutText() throws {
        #if !targetEnvironment(simulator)
        throw XCTSkip("Disposable simulator fixture only")
        #endif
        continueAfterFailure = false
        let app = XCUIApplication(bundleIdentifier:"app.shenzhen.messenger.keyboard-fixture")
        app.launchArguments = ["-AppleLanguages","(en)","-AppleLocale","en_US","-image-scan","-no-match","-appearance","Night"]
        app.launch()
        XCTAssertTrue(app.buttons["Open photo"].waitForExistence(timeout:6))
        app.buttons["Open photo"].tap()
        XCTAssertTrue(app.buttons["Text & QR"].waitForExistence(timeout:7))
        XCTAssertTrue(app.buttons["Send"].isEnabled)
        XCTAssertTrue(app.buttons["Cancel"].exists)
        app.buttons["Text & QR"].firstMatch.tap()
        XCTAssertTrue(app.staticTexts["No text or QR codes"].waitForExistence(timeout:18))
        app.buttons["Rotate and scan"].firstMatch.tap()
        XCTAssertTrue(app.buttons["Try again"].waitForExistence(timeout:7))
        app.buttons["Try again"].tap()
        XCTAssertTrue(app.staticTexts["No text or QR codes"].waitForExistence(timeout:7))
        app.buttons["Done"].firstMatch.tap()
        XCTAssertTrue(app.buttons["Text & QR"].waitForExistence(timeout:5))
        XCTAssertTrue(app.buttons["Send"].isEnabled)
    }

    func testLinkedAppRooms() throws {
        #if !targetEnvironment(simulator)
        throw XCTSkip("Disposable simulator fixture only")
        #endif
        continueAfterFailure = false
        let app = XCUIApplication(bundleIdentifier:"app.shenzhen.messenger.keyboard-fixture")
        app.launchArguments = ["-AppleLanguages","(en)","-AppleLocale","en_US","-organizer","-plugins"]
        app.launch()
        func contains(_ label: String) -> XCUIElement {
            app.buttons.matching(NSPredicate(format:"label CONTAINS %@",label)).firstMatch
        }
        func tap(_ label: String) {
            let button = app.buttons[label].firstMatch
            XCTAssertTrue(button.waitForExistence(timeout:6),label)
            button.tap()
        }
        tap("Apps available to link")
        let desk = contains("example.desk")
        XCTAssertTrue(desk.waitForExistence(timeout:5))
        XCTAssertTrue(desk.label.contains("Ari"))
        desk.tap()
        tap("Link")
        let linked = app.buttons.matching(NSPredicate(format:"label CONTAINS 'example.desk' AND label CONTAINS 'Unlink'")).firstMatch
        XCTAssertTrue(linked.waitForExistence(timeout:5))
        app.navigationBars.buttons.firstMatch.tap()
        XCTAssertTrue(app.buttons["Desk"].waitForExistence(timeout:5))
        XCTAssertFalse(contains("Private note").exists)
        tap("Notes")
        XCTAssertTrue(contains("Other app only").waitForExistence(timeout:5))
        tap("Desk")
        XCTAssertTrue(contains("Ready tomorrow").waitForExistence(timeout:5))
        XCTAssertFalse(contains("Other app only").exists)
        let search = app.searchFields.firstMatch
        XCTAssertTrue(search.waitForExistence(timeout:5))
        search.tap()
        search.typeText("Orchids")
        let result = contains("Orchids in bloom")
        XCTAssertTrue(result.waitForExistence(timeout:5))
        result.tap()
        XCTAssertTrue(app.staticTexts["Orchids in bloom"].waitForExistence(timeout:5))
        XCTAssertFalse(app.staticTexts["Ready tomorrow"].exists)
        tap("Show conversation")
        XCTAssertTrue(app.staticTexts["Ready tomorrow"].waitForExistence(timeout:5))
        let field = app.textFields["Message"].firstMatch
        XCTAssertTrue(field.waitForExistence(timeout:6))
        field.tap()
        field.typeText("See you there")
        tap("Send")
        let warning = app.staticTexts.matching(NSPredicate(format:"label CONTAINS 'Reply target changed'")).firstMatch
        XCTAssertTrue(warning.waitForExistence(timeout:5))
        let edited = app.textViews.firstMatch.exists ? app.textViews.firstMatch : app.textFields.firstMatch
        XCTAssertEqual(edited.value as? String,"See you there")
        tap("Send")
        XCTAssertTrue(app.staticTexts["See you there"].waitForExistence(timeout:5))
        XCTAssertTrue(app.staticTexts.matching(NSPredicate(format:"label CONTAINS 'Submitted to app'")).firstMatch.exists)
        XCTAssertTrue(app.keyboards.firstMatch.exists)
        app.navigationBars.buttons.firstMatch.tap()
        XCTAssertTrue(contains("Garden").waitForExistence(timeout:5))
        XCTAssertFalse(contains("2 unread").exists)
    }

    func testUpdateSettings() throws {
        #if !targetEnvironment(simulator)
        throw XCTSkip("Disposable simulator fixture only")
        #endif
        continueAfterFailure = false
        let app = XCUIApplication(bundleIdentifier:"app.shenzhen.messenger.keyboard-fixture")
        app.launchArguments = ["-AppleLanguages","(en)","-AppleLocale","en_US","-organizer"]
        app.launch()
        let settings = app.buttons["Settings"].firstMatch
        XCTAssertTrue(settings.waitForExistence(timeout:6))
        settings.tap()
        XCTAssertTrue(app.buttons["Assistant chat"].waitForExistence(timeout:5))
        let update = app.buttons["App updates"].firstMatch
        XCTAssertTrue(update.waitForExistence(timeout:6))
        if !update.isHittable { app.swipeUp() }
        let alerts = app.buttons["Notifications and sounds"].firstMatch
        XCTAssertTrue(alerts.exists)
        XCTAssertLessThan(update.frame.midY, alerts.frame.midY)
        update.tap()
        XCTAssertTrue(app.navigationBars["App updates"].waitForExistence(timeout:5))
        XCTAssertTrue(app.staticTexts.matching(NSPredicate(format:"label CONTAINS 'Development'")).firstMatch.waitForExistence(timeout:5))
        XCTAssertFalse(app.buttons["Check for updates"].exists)
    }

    func testManualChatFolder() throws {
        #if !targetEnvironment(simulator)
        throw XCTSkip("Disposable simulator fixture only")
        #endif
        continueAfterFailure = false
        let app = XCUIApplication(bundleIdentifier:"app.shenzhen.messenger.keyboard-fixture")
        app.launchArguments = ["-AppleLanguages","(en)","-AppleLocale","en_US","-organizer"]
        app.launch()
        for title in ["Edit","Select chats","Ari","Night sky","Add to folder","New folder"] {
            let button = app.buttons.matching(NSPredicate(format:"label CONTAINS %@",title)).firstMatch
            XCTAssertTrue(button.waitForExistence(timeout:6),title)
            button.tap()
        }
        let field = app.textFields["Folder name"].firstMatch
        XCTAssertTrue(field.waitForExistence(timeout:6))
        field.tap()
        field.typeText("Field notes")
        app.buttons["Save"].firstMatch.tap()
        let tab = app.buttons["Field notes"].firstMatch
        XCTAssertTrue(tab.waitForExistence(timeout:6))
        tab.tap()
        let chats = app.buttons
        for name in ["Ari","Night sky"] {
            XCTAssertTrue(chats.matching(NSPredicate(format:"label CONTAINS %@",name)).firstMatch.waitForExistence(timeout:3))
        }
        let other = chats.matching(NSPredicate(format:"label CONTAINS 'Sam'")).firstMatch
        XCTAssertFalse(other.exists)
        app.buttons["All chats"].firstMatch.tap()
        XCTAssertTrue(other.waitForExistence(timeout:4))
    }

    func testAgentAccessAndDeletion() throws {
        #if !targetEnvironment(simulator)
        throw XCTSkip("Disposable simulator fixture only")
        #endif
        continueAfterFailure = false
        let app = XCUIApplication(bundleIdentifier:"app.shenzhen.messenger.keyboard-fixture")
        app.launchArguments = ["-AppleLanguages","(en)","-AppleLocale","en_US","-organizer"]
        app.launch()
        func tap(_ name: String) {
            let item = app.buttons[name].firstMatch
            XCTAssertTrue(item.waitForExistence(timeout:5),name)
            item.tap()
        }
        tap("Assistant")
        tap("Switch agent")
        tap("New agent")
        let field = app.alerts.textFields.firstMatch
        XCTAssertTrue(field.waitForExistence(timeout:4))
        field.tap()
        field.typeText("Scout")
        tap("Create")
        XCTAssertTrue(app.buttons["Set up OpenRouter"].waitForExistence(timeout:5))
        tap("Choose chats")
        tap("Until revoked")
        let toggle = app.switches["All chats"].firstMatch
        XCTAssertTrue(toggle.waitForExistence(timeout:4))
        toggle.coordinate(withNormalizedOffset:CGVector(dx:0.90,dy:0.50)).tap()
        XCTAssertEqual(toggle.value as? String,"1")
        tap("Save")
        XCTAssertTrue(app.alerts["Allow Scout until revoked?"].waitForExistence(timeout:5))
        XCTAssertTrue(app.alerts.staticTexts.matching(NSPredicate(format:"label CONTAINS 'future chats' AND label CONTAINS 'Anonymous labels'")).firstMatch.exists)
        tap("Save access")
        let grant = app.buttons.matching(NSPredicate(format:"label CONTAINS 'Until revoked' AND label CONTAINS 'All chats'")).firstMatch
        XCTAssertTrue(grant.waitForExistence(timeout:5))
        grant.tap()
        tap("Revoke ongoing access")
        XCTAssertTrue(app.buttons["Choose chats"].waitForExistence(timeout:5))
        XCTAssertFalse(grant.exists)
        tap("Switch agent")
        tap("Delete this agent")
        tap("Delete agent")
        XCTAssertTrue(app.buttons["Set up OpenRouter"].waitForExistence(timeout:5))
        tap("Switch agent")
        XCTAssertTrue(app.buttons["New agent"].waitForExistence(timeout:5))
        XCTAssertFalse(app.buttons.matching(NSPredicate(format:"label CONTAINS 'Scout'")).firstMatch.exists)
    }

    private func saveScreenshot(_ name: String, _ app: XCUIApplication) {
        let attachment = XCTAttachment(screenshot: app.screenshot())
        attachment.name = name
        attachment.lifetime = .keepAlways
        add(attachment)
    }
}
