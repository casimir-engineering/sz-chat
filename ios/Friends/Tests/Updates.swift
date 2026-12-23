import Foundation

@main struct TestUpdates {
    static func main() throws {
        let bundle = "app.shenzhen.messenger"
        precondition(UpdateChannel.detect(id: bundle, embeddedProfile: false, receipt: "receipt") == .store)
        precondition(UpdateChannel.detect(id: bundle, embeddedProfile: false, receipt: "sandboxReceipt") == .beta)
        precondition(UpdateChannel.detect(id: bundle, embeddedProfile: true, receipt: "sandboxReceipt") == .development)
        precondition(UpdateChannel.detect(id: bundle + ".fixture", embeddedProfile: false, receipt: nil) == .development)
        precondition(UpdateChannel.betaLink("1234abCD")?.host == "testflight.apple.com")
        for code in ["1234abCD\n", "a", "//host/x", "a?b&c=d#"] {
            precondition(UpdateChannel.betaLink(code) == nil)
        }
        let now = Date()
        for (age, failed, expected) in [(86399, false, false), (86400, false, true), (-1, false, true),
                                         (3599, true, false), (3600, true, true)] {
            precondition(StoreRelease.due(now: now, previous: now.addingTimeInterval(-Double(age)), failed: failed) == expected)
        }
        func lookup(_ version: String, _ id: Int = 123, bundleID: String = bundle) throws -> StoreRelease? {
            let data = try JSONSerialization.data(withJSONObject: ["results": [
                ["bundleId": bundleID, "version": version, "trackId": id, "trackViewUrl": "https://example.invalid/"]
            ]])
            return try StoreRelease.find(data, bundle: bundle, installed: "2.9.0")
        }
        let update = try lookup("2.10")
        precondition(update?.link?.absoluteString == "https://apps.apple.com/app/id123")
        for v in ["2.9", "2.9.0", "2.8.99"] {
            let release = try lookup(v)
            precondition(release == nil)
        }
        for v in ["", "2.x", "2..1", "3.1.2.3", "+4"] {
            do { _ = try lookup(v); fatalError("Malformed version accepted") } catch is URLError {}
        }
        do { _ = try lookup("3", bundleID: "another.app"); fatalError("Wrong app accepted") } catch is URLError {}
        do { _ = try lookup("3", -1); fatalError("Bad ID accepted") } catch is URLError {}
        print("Store release parsing, channel detection, link validation and daily check scheduling passed")
    }
}
