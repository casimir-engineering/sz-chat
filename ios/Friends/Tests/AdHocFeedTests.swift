import Foundation
import CryptoKit

@main struct AdHocTests {
    static func main() async throws {
        let args = CommandLine.arguments
        if args.count == 3 {
            let key = try P256.Signing.PublicKey(pemRepresentation: String(contentsOfFile: args[1], encoding: .utf8))
            let release = try AdHocRelease.verify(Data(contentsOf: URL(fileURLWithPath: args[2])), key: key.derRepresentation)
            precondition(release.valid(at: Date()))
            print("Verified Python-signed iOS feed using Swift CryptoKit")
            return
        }
        let publicKey = try P256.Signing.PublicKey(pemRepresentation:
            String(contentsOfFile: "../../updates/release-public.pem", encoding: .utf8))
        precondition(publicKey.derRepresentation == AdHocRelease.key)
        let signer = P256.Signing.PrivateKey()
        let key = signer.publicKey.derRepresentation
        let now = Date(timeIntervalSince1970: 1800000000)
        let access = String(repeating: "a", count: 64)
        let hash = String(repeating: "b", count: 64)
        let valid: [String: Any] = [
            "schema": 1, "bundle": "app.shenzhen.messenger", "platform": "ios-adhoc", "build": 24,
            "version": "0.5.0", "size": 23000000, "sha256": hash, "expires": 1800010000
        ]
        func manifest(_ changes: [String: Any] = [:], corrupt: Bool = false) throws -> Data {
            let payload = try JSONSerialization.data(withJSONObject: valid.merging(changes) { _, v in v })
            let signature = try signer.signature(for: payload).derRepresentation
            return try JSONSerialization.data(withJSONObject: [
                "payload": (corrupt ? payload + Data(" ".utf8) : payload).base64EncodedString(),
                "signature": signature.base64EncodedString()
            ])
        }
        let signed = try manifest()
        let item = try AdHocRelease.verify(signed, key: key)
        precondition(item.label == "0.5.0 (24)")
        precondition(item.accepts(previous: nil, installed: 23, now: now))
        precondition(!item.accepts(previous: nil, installed: 25, now: now))
        precondition(!item.accepts(previous: item, installed: 23, now: now.addingTimeInterval(10000)))
        for input in [["version": "2.0.0\n"], ["version": "3.x"], ["sha256": String(hash.dropFirst())],
                      ["sha256": hash.uppercased()], ["platform":"android-arm64"], ["bundle":"app.fake"]] {
            let data = try manifest(input)
            precondition((try? AdHocRelease.verify(data, key: key)) == nil)
        }
        for input in [["schema":2], ["build":0], ["size":268435457]] {
            let data = try manifest(input)
            precondition((try? AdHocRelease.verify(data, key: key)) == nil)
        }
        let corrupt = try manifest(corrupt: true)
        precondition((try? AdHocRelease.verify(corrupt, key: key)) == nil)
        precondition((try? AdHocRelease.verify(signed)) == nil)
        precondition((try? AdHocRelease.verify(Data(count:16385), key:key)) == nil)
        let swapped = try manifest(["sha256":access])
        let rollback = try manifest(["build":23])
        var requests = [URL]()
        let (fallback, _) = try await AdHocFeed.check(installed:23, previous:item, now:now, key:key) { url in
            requests.append(url)
            switch requests.count {
            case 1: return rollback
            case 2: return swapped
            default: return signed
            }
        }
        precondition(requests == AdHocFeed.catalogs && fallback == item)
        requests = []
        let (primary, _) = try await AdHocFeed.check(installed:23, previous:nil, now:now, key:key) { url in
            requests.append(url)
            return signed
        }
        precondition(primary == item && requests == [AdHocFeed.github])
        do {
            _ = try await AdHocFeed.check(installed:23, previous:nil, now:now, key:key) { _ in corrupt }
            fatalError("Invalid signatures accepted")
        } catch URLError.resourceUnavailable {}
        for arg in ["", access + "/", String(access.dropFirst()), access.uppercased()] {
            do {
                _ = try await AdHocFeed.landing(item, access:arg, installed:23, now:now) { _ in
                    fatalError("Contacted server with invalid access")
                }
                fatalError("Bad link")
            } catch URLError.badURL {}
        }
        for (installed, time) in [(24, now), (23, now.addingTimeInterval(10001))] {
            do {
                _ = try await AdHocFeed.landing(item, access:access, installed:installed, now:time) { _ in
                    fatalError("Expired or already installed")
                }
                fatalError("Invalid handoff")
            } catch URLError.badURL {}
        }
        let link = try await AdHocFeed.landing(item, access:access, installed:23, now:now) { url in
            if url.host == AdHocFeed.origins[0] { throw URLError(.timedOut) }
            return true
        }
        precondition(link.absoluteString == "https://friends-iroh.numberslabs.com/sz-chat/ios/\(access)/24/\(hash)/index.html")
        let cdn = URL(string:"https://release-assets.githubusercontent.com/asset?download=1")!
        precondition(AdHocFeed.permits(cdn, from:AdHocFeed.github))
        precondition(!AdHocFeed.permits(cdn, from:link))
        precondition(!AdHocFeed.permits(cdn, from:AdHocFeed.catalogs[1]))
        for url in ["http://objects.githubusercontent.com/a","https://github.com/another/repo",
                    "https://user@objects.githubusercontent.com/a","https://objects.githubusercontent.com.evil.invalid/file"] {
            precondition(!AdHocFeed.permits(URL(string:url)!, from:AdHocFeed.github))
        }
        print("Ad hoc pin, signature, expiry, rollback, build identity, mirror fallback and install links passed")
    }
}
