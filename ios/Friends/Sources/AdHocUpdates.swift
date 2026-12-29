#if SZ_ADHOC
import CryptoKit
import Foundation

/// Only present in the privately provisioned target. A signed feed can specify
/// a version and digest, never an install origin, URL, access token or command.
struct AdHocRelease: Codable, Equatable {
    let schema: Int
    let platform: String
    let bundle: String
    let build: Int
    let version: String
    let size: Int
    let sha256: String
    let expires: Int64
    /// What it brings, a line each. Not every version says so.
    var notes: String?

    var label: String { "\(version) (\(build))" }
    var lines: [String] { (notes ?? "").split(separator:"\n").map { $0.trimmingCharacters(in:.whitespaces) }.filter { !$0.isEmpty } }
    func valid(at now: Date) -> Bool { TimeInterval(expires) > now.timeIntervalSince1970 }

    private struct Envelope: Decodable {
        let payload: Data
        let signature: Data
    }

    static let key = Data(base64Encoded:
        "MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEw6/tX30nugT2QETh/Yifwnl21pIq" +
        "8ots/CIJ135mHIR0J9jir6B1Ud4p3UdeNk9yKJKCLh2iLnAvJ7aVxa6sSw==")!

    static func hex(_ value: String) -> Bool {
        value.utf8.count == 64 && value.utf8.allSatisfy { (48...57).contains($0) || (97...102).contains($0) }
    }

    static func verify(_ data: Data, key: Data = key) throws -> Self {
        guard data.count <= 16384 else { throw URLError(.dataLengthExceedsMaximum) }
        let decoder = JSONDecoder()
        let envelope = try decoder.decode(Envelope.self, from: data)
        let verifier = try P256.Signing.PublicKey(derRepresentation: key)
        let signature = try P256.Signing.ECDSASignature(derRepresentation: envelope.signature)
        guard verifier.isValidSignature(signature, for: envelope.payload) else { throw URLError(.badServerResponse) }
        let item = try decoder.decode(Self.self, from: envelope.payload)
        guard item.schema == 1, item.bundle == "app.shenzhen.messenger", item.platform == "ios-adhoc",
              (1...2147483647).contains(item.build), (1...268435456).contains(item.size), hex(item.sha256),
              item.version.utf8.count <= 64, item.version.range(of: #"\A[0-9]+(\.[0-9]+){0,2}\z"#,
                                                               options: .regularExpression) != nil,
              (item.notes ?? "").unicodeScalars.count <= 1000 else {
            throw URLError(.cannotParseResponse)
        }
        return item
    }

    func accepts(previous: Self?, installed: Int, now: Date) -> Bool {
        guard valid(at: now), build >= installed else { return false }
        guard let previous else { return true }
        return build > previous.build || self == previous
    }
}

struct AdHocFeed {
    static let origins = ["friends.meerkat.orgabots.com", "friends-iroh.numberslabs.com"]
    static let filename = "SZChat-ios-adhoc.json"
    static let github = URL(string: "https://github.com/casimir-engineering/sz-chat/releases/latest/download/" + filename)!
    static let catalogs = [github] + origins.map { URL(string: "https://\($0)/sz-chat/ios/latest/" + filename)! }

    static func permits(_ destination: URL, from original: URL?) -> Bool {
        guard original == github, destination.scheme == "https", destination.port == nil,
              destination.user == nil, destination.password == nil, destination.fragment == nil else { return false }
        switch destination.host {
        case "github.com":
            return destination.path.hasPrefix("/casimir-engineering/sz-chat/releases/download/")
                && destination.lastPathComponent == filename
        case "objects.githubusercontent.com", "release-assets.githubusercontent.com": return true
        default: return false
        }
    }

    static func check(installed: Int, previous: AdHocRelease?, now: Date = Date(),
                      key: Data = AdHocRelease.key, fetch: (URL) async throws -> Data) async throws -> (AdHocRelease, Data) {
        for url in catalogs {
            try Task.checkCancellation()
            do {
                let data = try await fetch(url)
                let next = try AdHocRelease.verify(data, key: key)
                if next.accepts(previous: previous, installed: installed, now: now) { return (next, data) }
            } catch is CancellationError { throw CancellationError() }
              catch { continue }
        }
        throw URLError(.resourceUnavailable)
    }

    static func landing(_ release: AdHocRelease, access: String, installed: Int, now: Date = Date(),
                        available: (URL) async throws -> Bool) async throws -> URL {
        guard AdHocRelease.hex(access), AdHocRelease.hex(release.sha256),
              release.build > installed, release.valid(at: now) else { throw URLError(.badURL) }
        for host in origins {
            try Task.checkCancellation()
            let path = "/sz-chat/ios/\(access)/\(release.build)/\(release.sha256)/index.html"
            let url = URL(string: "https://\(host)" + path)!
            if (try? await available(url)) == true { return url }
        }
        throw URLError(.resourceUnavailable)
    }

    /// Has iOS ask right away whether to install what the page offers.
    static func question(_ page: URL) -> URL? {
        let manifest = page.deletingLastPathComponent().appendingPathComponent("manifest.plist").absoluteString
        guard let value = manifest.addingPercentEncoding(withAllowedCharacters: .alphanumerics) else { return nil }
        return URL(string: "itms-services://?action=download-manifest&url=" + value)
    }
}

final class AdHocTransport: NSObject, URLSessionTaskDelegate {
    func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
                    newRequest request: URLRequest, completionHandler: @escaping (URLRequest?) -> Void) {
        guard let url = request.url, AdHocFeed.permits(url, from: task.originalRequest?.url),
              task.countOfBytesReceived < 16384 else { completionHandler(nil); return }
        completionHandler(request)
    }

    private func session() -> URLSession {
        let config = URLSessionConfiguration.ephemeral
        config.urlCache = nil
        config.httpCookieStorage = nil
        config.urlCredentialStorage = nil
        config.timeoutIntervalForRequest = 5
        config.timeoutIntervalForResource = 7
        return URLSession(configuration: config, delegate: self, delegateQueue: nil)
    }

    func manifest(_ url: URL) async throws -> Data {
        let client = session()
        defer { client.invalidateAndCancel() }
        let (bytes, response) = try await client.bytes(from: url)
        guard let http = response as? HTTPURLResponse, http.statusCode == 200,
              let final = http.url, final == url || AdHocFeed.permits(final, from: url),
              http.expectedContentLength <= 16384 else { throw URLError(.badServerResponse) }
        var data = Data()
        for try await byte in bytes {
            guard data.count < 16384 else { throw URLError(.dataLengthExceedsMaximum) }
            data.append(byte)
        }
        return data
    }

    func available(_ url: URL) async throws -> Bool {
        var request = URLRequest(url: url)
        request.httpMethod = "HEAD"
        let client = session()
        defer { client.invalidateAndCancel() }
        let (_, response) = try await client.data(for: request)
        return (response as? HTTPURLResponse)?.statusCode == 200 && response.url == url && response.mimeType == "text/html"
    }
}
#endif
