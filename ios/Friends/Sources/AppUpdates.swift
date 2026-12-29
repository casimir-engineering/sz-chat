import Foundation

enum UpdateChannel: Equatable {
    case development, testFlight, store
    #if SZ_ADHOC
    case adHoc
    #endif

    static func detect(id: String?, embeddedProfile: Bool, receipt: String?) -> Self {
        guard id == "app.shenzhen.messenger", !embeddedProfile else { return .development }
        return receipt == "sandboxReceipt" ? .testFlight : .store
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
#if SZ_ADHOC
import BackgroundTasks
import UserNotifications
#endif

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
    let version: String
    let build: String
    let channel: UpdateChannel
    @Published private(set) var release: StoreRelease?
    @Published private(set) var checking = false
    @Published private(set) var failed = false
    @Published private(set) var lastCheck: Date?
    private var lastAttempt: Date?
    #if SZ_ADHOC
    @Published private var candidate: AdHocRelease?
    @Published private(set) var preparing = false
    @Published private(set) var unavailable = false
    /// The notification about a new version was tapped.
    @Published var wanted = false
    /// A new version is announced, but can’t be installed yet.
    private var early = false
    nonisolated static let refreshID = "app.shenzhen.messenger.update"
    private var access: String = ""
    var upgrade: AdHocRelease? {
        guard let candidate, candidate.valid(at: Date()), candidate.build > (Int(build) ?? Int.max) else { return nil }
        return candidate
    }
    #if targetEnvironment(simulator)
    private var simulated = false
    init(fixture: Bool) {
        precondition(fixture)
        version = "0.5.0"
        build = "23"
        channel = .adHoc
        simulated = true
        access = String(repeating: "a", count: 64)
        candidate = AdHocRelease(schema: 1, platform: "ios-adhoc", bundle: "app.shenzhen.messenger", build: 24,
                                 version: "0.5.1", size: 1024, sha256: String(repeating: "b", count: 64),
                                 expires: Int64(Date().timeIntervalSince1970) + 3600)
        lastCheck = Date()
    }
    #endif
    #endif
    private init() {
        version = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? ""
        build = Bundle.main.infoDictionary?["CFBundleVersion"] as? String ?? ""
        #if SZ_ADHOC
        access = Bundle.main.infoDictionary?["SZAdHocAccess"] as? String ?? ""
        channel = Bundle.main.bundleIdentifier == "app.shenzhen.messenger" && AdHocRelease.hex(access)
            && Bundle.main.url(forResource: "embedded", withExtension: "mobileprovision") != nil ? .adHoc : .development
        if channel == .adHoc, let cache = UserDefaults.standard.dictionary(forKey: "adHocCheck"),
           let raw = cache["signed"] as? Data, let verified = try? AdHocRelease.verify(raw) {
            candidate = verified
            if cache["build"] as? String == build, verified.valid(at: Date()), verified.build >= (Int(build) ?? Int.max),
               let date = cache["checked"] as? Date {
                lastCheck = date
                lastAttempt = date
            }
        }
        #elseif targetEnvironment(simulator)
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
    #if SZ_ADHOC
    func schedule() {
        #if !targetEnvironment(simulator)
        let request = BGAppRefreshTaskRequest(identifier: Self.refreshID)
        let next = (lastAttempt ?? Date()).addingTimeInterval(failed || early ? 3600 : 86400)
        request.earliestBeginDate = next
        // The foreground check remains available if Background App Refresh is off.
        try? BGTaskScheduler.shared.submit(request)
        #endif
    }

    func refresh(manual: Bool = false) async {
        guard channel == .adHoc, !checking, let installed = Int(build), installed > 0 else { return }
        guard manual || StoreRelease.due(now: Date(), previous: lastAttempt, failed: failed || early) else {
            schedule()
            return
        }
        checking = true
        lastAttempt = Date()
        unavailable = false
        early = false
        defer { checking = false; schedule() }
        #if targetEnvironment(simulator)
        if simulated { lastCheck = Date(); return }
        #endif
        do {
            let (next, raw) = try await AdHocFeed.check(installed: installed, previous: candidate,
                                                        fetch: AdHocTransport().manifest)
            try Task.checkCancellation()
            candidate = next
            failed = false
            let date = Date()
            lastCheck = date
            UserDefaults.standard.set(["build": build, "checked": date, "signed": raw] as [String: Any],
                                      forKey: "adHocCheck")
        } catch { failed = true }
        await tell()
    }

    /// Once for each version, and only when it can be installed. In the open app, Settings shows it.
    private func tell() async {
        guard UIApplication.shared.applicationState == .background, let upgrade, let installed = Int(build),
              UserDefaults.standard.integer(forKey: "adHocTold") < upgrade.build else { return }
        guard (try? await AdHocFeed.landing(upgrade, access: access, installed: installed,
                                            available: AdHocTransport().available)) != nil else { early = true; return }
        let content = UNMutableNotificationContent()
        content.title = "SZ Chat"
        content.body = "A new version is ready. Tap to install it."
        let center = UNUserNotificationCenter.current()
        guard [.authorized, .provisional].contains(await center.notificationSettings().authorizationStatus),
              (try? await center.add(UNNotificationRequest(identifier: Self.refreshID, content: content, trigger: nil))) != nil else { return }
        UserDefaults.standard.set(upgrade.build, forKey: "adHocTold")
    }

    /// What the notification offered is installed by now.
    func tidy() {
        if upgrade == nil { UNUserNotificationCenter.current().removeDeliveredNotifications(withIdentifiers: [Self.refreshID]) }
    }

    /// iOS asks whether to install. If it can’t be asked from here, the page with the same version opens.
    func install(_ open: OpenURLAction) async {
        unavailable = false
        guard let page = await installLink(), !Task.isCancelled else { return }
        open(AdHocFeed.question(page) ?? page) { accepted in
            if !accepted { open(page) { if !$0 { self.unavailable = true } } }
        }
    }

    func installLink() async -> URL? {
        guard let upgrade, let installed = Int(build), !preparing, !checking else { return nil }
        preparing = true
        unavailable = false
        defer { preparing = false }
        do {
            #if targetEnvironment(simulator)
            if simulated {
                return try await AdHocFeed.landing(upgrade, access: access, installed: installed) { _ in true }
            }
            #endif
            let link = try await AdHocFeed.landing(upgrade, access: access, installed: installed,
                                                   available: AdHocTransport().available)
            guard self.upgrade == upgrade, !Task.isCancelled else { return nil }
            return link
        } catch { unavailable = true; return nil }
    }
    #endif

    func check(manual: Bool = false) {
        #if SZ_ADHOC
        if channel == .adHoc {
            Task { await refresh(manual: manual) }
            return
        }
        #endif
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

extension AppUpdates {
    /// Whether the page has these buttons, and they can be used now.
    var offersCheck: Bool {
        switch channel {
        #if SZ_ADHOC
        case .adHoc: return !preparing && !checking
        #endif
        case .store: return !checking
        default: return false
        }
    }
    var offersInstall: Bool {
        #if SZ_ADHOC
        return channel == .adHoc && upgrade != nil && !preparing && !checking
        #else
        return false
        #endif
    }
}

struct AppUpdateRow: View {
    @ObservedObject var updates: AppUpdates
    init(updates: AppUpdates? = nil) { self.updates = updates ?? .shared }
    var body: some View {
        NavigationLink {
            AppUpdateSettings(updates: updates)
        } label: {
            Label("App updates", systemImage: "arrow.down.circle").shown()
            #if SZ_ADHOC
            if let next = updates.upgrade { Spacer(); Text(next.label).foregroundStyle(.tint) }
            #endif
            if let release = updates.release { Spacer(); Text(release.version).foregroundStyle(.tint) }
        }
    }
}

struct AppUpdateSettings: View {
    #if SZ_ADHOC
    @Environment(\.openURL) private var openURL
    @State private var handoff: Task<Void, Never>?
    #endif
    @ObservedObject var updates: AppUpdates
    init(updates: AppUpdates? = nil) { self.updates = updates ?? .shared }
    /// What the version brings that can be installed now.
    private var offered: (title: String, lines: [String])? {
        #if SZ_ADHOC
        guard let next = updates.upgrade, !next.lines.isEmpty else { return nil }
        return (next.label,next.lines)
        #else
        return nil
        #endif
    }
    var body: some View {
        List {
            Section {
                LabeledContent("SZ Chat", value: "\(updates.version) (\(updates.build))")
                switch updates.channel {
                #if SZ_ADHOC
                case .adHoc:
                    if let next = updates.upgrade {
                        LabeledContent("Available", value: next.label)
                        Button(words:"Update now") {
                            handoff = Task { await updates.install(openURL) }
                        }.disabled(updates.preparing || updates.checking).findable("Update now")
                    } else if updates.lastCheck != nil && !updates.failed && !updates.checking {
                        Words("Up to date").foregroundStyle(.secondary)
                    }
                    if updates.unavailable {
                        Words("The update isn’t ready to install yet. Try again later.").foregroundStyle(.secondary)
                    } else if updates.failed {
                        Words("Couldn’t check for updates. Try again later.").foregroundStyle(.secondary)
                    }
                    Button { updates.check(manual: true) } label: {
                        HStack {
                            Words("Check for updates")
                            if updates.checking || updates.preparing { Spacer(); ProgressView() }
                        }
                    }.disabled(updates.preparing || updates.checking).findable("Check for updates")
                #endif
                case .store:
                    if let release = updates.release, let link = release.link {
                        Link("Update to \(release.version)", destination: link)
                    } else if updates.lastCheck != nil && !updates.failed && !updates.checking {
                        Words("Up to date").foregroundStyle(.secondary)
                    }
                    if updates.failed { Words("Couldn’t check for updates.").foregroundStyle(.secondary) }
                    Button { updates.check(manual: true) } label: {
                        if updates.checking { ProgressView() } else { Words("Check for updates") }
                    }.disabled(updates.checking).findable("Check for updates")
                case .testFlight: EmptyView()
                case .development:
                    LabeledContent("Build", value: "Development")
                }
            } footer: {
                switch updates.channel {
                #if SZ_ADHOC
                case .adHoc:
                    Words("Your iPhone asks before it installs the new version. SZ Chat closes when it’s ready to use. Your chats stay as they are. Don’t delete SZ Chat first: that deletes them.")
                #endif
                case .store: Words("SZ Chat checks daily when you open the app. Turn on App Updates in App Store settings for automatic installation.")
                case .testFlight: Words("New versions come through the TestFlight app. Don’t delete SZ Chat first: that deletes your chats.")
                case .development: Words("New versions of this build are installed from your Mac. Don’t delete SZ Chat first: that deletes your chats.")
                }
            }
            WhatsNew.List(version:updates.version,offered:offered)
        }
        #if SZ_ADHOC
        .onDisappear { handoff?.cancel() }
        #endif
        .leadsToRow()
        .screen("App updates").navigationBarTitleDisplayMode(.inline)
        .scanButton()
    }
}
#endif
