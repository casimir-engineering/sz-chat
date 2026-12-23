import Foundation

enum UpdateChannel: Equatable {
    case development, beta, store

    static func detect(id: String?, embeddedProfile: Bool, receipt: String?) -> Self {
        guard id == "app.shenzhen.messenger", !embeddedProfile else { return .development }
        return receipt == "sandboxReceipt" ? .beta : .store
    }

    static func betaLink(_ token: String?) -> URL? {
        guard let token, token.range(of: #"^[A-Za-z0-9]{8}$"#, options: .regularExpression) != nil,
              token.utf8.count == 8 else { return nil }
        return URL(string: "https://testflight.apple.com/join/" + token)
    }
}

struct StoreRelease: Decodable, Equatable {
    let version: String
    let trackId: Int64
    let bundleId: String
    var link: URL? { URL(string: "https://apps.apple.com/app/id\(trackId)") }

    private struct Lookup: Decodable { let results: [StoreRelease] }

    static func find(_ data: Data, bundle: String, installed: String) throws -> StoreRelease? {
        let matches = try JSONDecoder().decode(Lookup.self, from: data).results.filter { $0.bundleId == bundle }
        guard matches.count == 1, let app = matches.first, app.trackId > 0 else {
            throw URLError(.cannotParseResponse)
        }
        func parts(_ version: String) throws -> [Int] {
            let fields = version.split(separator: ".", omittingEmptySubsequences: false)
            guard (1...3).contains(fields.count) else { throw URLError(.cannotParseResponse) }
            return try fields.map {
                guard !$0.isEmpty, $0.utf8.allSatisfy({ (48...57).contains($0) }), let n = Int($0) else {
                    throw URLError(.cannotParseResponse)
                }
                return n
            } + Array(repeating: 0, count: 3 - fields.count)
        }
        return try parts(installed).lexicographicallyPrecedes(parts(app.version)) ? app : nil
    }
    static func due(now: Date, previous: Date?, failed: Bool) -> Bool {
        guard let previous else { return true }
        let age = now.timeIntervalSince(previous)
        return age < 0 || age >= (failed ? 3600 : 86400)
    }
}

#if os(iOS)
import SwiftUI

private final class StoreLookup: NSObject, URLSessionTaskDelegate {
    func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
                    newRequest request: URLRequest, completionHandler: @escaping (URLRequest?) -> Void) {
        completionHandler(nil)
    }

    func check(installed: String) async throws -> StoreRelease? {
        let bundle = "app.shenzhen.messenger"
        var endpoint = URLComponents(string: "https://itunes.apple.com/lookup")!
        var items = [URLQueryItem(name: "bundleId", value: bundle)]
        if let region = Locale.current.region?.identifier, region.utf8.count == 2 {
            items.append(URLQueryItem(name: "country", value: region))
        }
        endpoint.queryItems = items
        let config = URLSessionConfiguration.ephemeral
        config.urlCache = nil
        config.httpCookieStorage = nil
        config.urlCredentialStorage = nil
        config.timeoutIntervalForResource = 15
        let session = URLSession(configuration: config, delegate: self, delegateQueue: nil)
        defer { session.invalidateAndCancel() }
        let (bytes, response) = try await session.bytes(from: endpoint.url!)
        guard let http = response as? HTTPURLResponse, http.statusCode == 200, http.url == endpoint.url else {
            throw URLError(.badServerResponse)
        }
        var data = Data()
        for try await byte in bytes {
            guard data.count < 524288 else { throw URLError(.dataLengthExceedsMaximum) }
            data.append(byte)
        }
        return try StoreRelease.find(data, bundle: bundle, installed: installed)
    }
}

@MainActor
final class AppUpdates: ObservableObject {
    static let shared = AppUpdates()
    let version = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? ""
    let build = Bundle.main.infoDictionary?["CFBundleVersion"] as? String ?? ""
    let channel: UpdateChannel
    @Published private(set) var release: StoreRelease?
    @Published private(set) var checking = false
    @Published private(set) var failed = false
    @Published private(set) var lastCheck: Date?
    private var lastAttempt: Date?
    private init() {
        #if targetEnvironment(simulator)
        channel = .development
        #else
        channel = .detect(id: Bundle.main.bundleIdentifier,
                          embeddedProfile: Bundle.main.url(forResource: "embedded", withExtension: "mobileprovision") != nil,
                          receipt: Bundle.main.appStoreReceiptURL?.lastPathComponent)
        #endif
        // Revalidate any cached result against the currently installed version on upgrade.
        if channel == .store, let cache = UserDefaults.standard.dictionary(forKey: "storeCheck"),
           cache["build"] as? String == build, let date = cache["checked"] as? Date {
            lastAttempt = date
            lastCheck = date
            if let version = cache["newer"] as? String, let id = cache["id"] as? Int64, id > 0 {
                release = StoreRelease(version: version, trackId: id, bundleId: "app.shenzhen.messenger")
            }
        }
    }
    func check(manual: Bool = false) {
        guard channel == .store, !checking,
              manual || StoreRelease.due(now: Date(), previous: lastAttempt, failed: failed) else { return }
        checking = true
        lastAttempt = Date()
        Task {
            defer { checking = false }
            do {
                release = try await StoreLookup().check(installed: version)
                failed = false
                let date = Date()
                lastCheck = date
                var cache: [String: Any] = ["build": build, "checked": date]
                if let release { cache["newer"] = release.version; cache["id"] = release.trackId }
                UserDefaults.standard.set(cache, forKey: "storeCheck")
            } catch { failed = true }
        }
    }
}

struct AppUpdateRow: View {
    @ObservedObject private var updates = AppUpdates.shared
    var body: some View {
        NavigationLink {
            AppUpdateSettings()
        } label: {
            Label("App updates", systemImage: "arrow.down.circle")
            if let release = updates.release { Spacer(); Text(release.version).foregroundStyle(.tint) }
        }
    }
}

struct AppUpdateSettings: View {
    @ObservedObject private var updates = AppUpdates.shared
    var body: some View {
        List {
            Section {
                LabeledContent("SZ Chat", value: "\(updates.version) (\(updates.build))")
                switch updates.channel {
                case .store:
                    if let release = updates.release, let link = release.link {
                        Link("Update to \(release.version)", destination: link)
                    } else if updates.lastCheck != nil && !updates.failed && !updates.checking {
                        Text("Up to date").foregroundStyle(.secondary)
                    }
                    if updates.failed { Text("Couldn’t check for updates.").foregroundStyle(.secondary) }
                    Button { updates.check(manual: true) } label: {
                        if updates.checking { ProgressView() } else { Text("Check for updates") }
                    }.disabled(updates.checking)
                case .beta:
                    LabeledContent("Updates", value: "TestFlight")
                    if let url = UpdateChannel.betaLink(Bundle.main.infoDictionary?["SZTestFlightCode"] as? String) {
                        Link("Open TestFlight", destination: url)
                    }
                case .development:
                    LabeledContent("Build", value: "Development")
                }
            } footer: {
                switch updates.channel {
                case .store: Text("SZ Chat checks daily when you open the app. Turn on App Updates in App Store settings for automatic installation.")
                case .beta: Text("In TestFlight, select SZ Chat and turn on Automatic Updates.")
                case .development: Text("Install new development builds from your Mac. Keep SZ Chat installed to preserve your chats.")
                }
            }
        }.navigationTitle("App updates").navigationBarTitleDisplayMode(.inline)
    }
}
#endif
