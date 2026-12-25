import Foundation

@MainActor
@objc(SZMacUpdate)
public final class MacUpdate: NSObject {
    @objc public static let shared = MacUpdate()
    @objc public var changed: ((String, Int, String) -> Void)?
    /// Makes the new app out of the installed one: app, file with the difference, SHA-256 of the installed app, size and
    /// SHA-256 of the new one, where it goes, folder for the work.
    @objc public var rebuild: ((String, String, String, Int, String, String, String) -> Bool)?
    private let feed: MacUpdateFeed
    private let app: URL
    private let cache: URL
    private let settings: UserDefaults
    private let current: Int
    private var active = false
    private var pendingPush = 0
    private var nextTry = Date.distantPast
    private var retryDelay: TimeInterval = 60
    private var lastPush = Date.distantPast
    private var stage: MacUpdateStage?
    private var release: MacRelease?
    private var approved = false
    private var lastCheck: Date? { settings.object(forKey: "update.lastSuccess") as? Date }
    private var highest: Int { max(current, settings.integer(forKey: "update.highest")) }

    init(feed: MacUpdateFeed = .production, app: URL = Bundle.main.bundleURL,
         settings: UserDefaults = .standard,
         cache: URL = URL.cachesDirectory.appendingPathComponent("app.shenzhen.szchat/updates")) {
        self.feed = feed
        self.app = app.resolvingSymlinksInPath()
        self.settings = settings
        self.cache = cache
        current = MacUpdateStage.build(app) ?? 0
    }

    static func due(_ last: Date?, now: Date) -> Bool {
        guard let last else { return true }
        return now < last || now.timeIntervalSince(last) >= 24 * 3600
    }

    @objc public func start() {
        guard current > 0 else { return }
        if settings.bool(forKey: "update.rollback") {
            settings.removeObject(forKey: "update.rollback")
            changed?("rollback", current, "")
        } else if !Self.due(lastCheck, now: Date()), highest == current {
            try? FileManager.default.removeItem(at: cache)
            changed?("current", current, "")
        }
        Task {
            while true {
                tick()
                try await Task.sleep(for: .seconds(60))
            }
        }
    }

    @objc public func push(_ build: Int) {
        guard build > highest, build <= Int(Int32.max) else { return }
        pendingPush = max(pendingPush, build)
        tick()
    }

    func tick() {
        guard !active && !approved else { return }
        let now = Date()
        if pendingPush > highest && now.timeIntervalSince(lastPush) >= 60 {
            lastPush = now
            pendingPush = 0
            check()
        } else if now >= nextTry && (Self.due(lastCheck, now: now) || (highest > current && stage == nil)) {
            check()
        }
    }

    @objc public func check() {
        guard !active && !approved && current > 0 else { return }
        active = true
        changed?("checking", current, "")
        Task {
            var downloaded = false
            defer {
                active = false
                if pendingPush > highest { tick() }
            }
            do {
                let (update, source) = try await feed.latest(minimum: highest)
                guard update.build >= highest else { throw UpdateFailure.invalid }
                if update.build > highest {
                    settings.set(update.build, forKey: "update.highest")
                    stage = nil
                }
                if update.build > current && stage == nil {
                    let app = app, build = current, cache = cache
                    changed?("downloading", 0, "")
                    stage = await fromDifference(update, source)
                    if stage == nil {
                        let archive = try await feed.download(update, from: source, to: cache) { [weak self] percent in
                            await self?.progress(percent)
                        }
                        downloaded = true
                        changed?("verifying", update.build, "")
                        stage = try await Task.detached(priority: .utility) {
                            try MacUpdateStage(app: app, current: build, release: update, archive: archive)
                        }.value
                    }
                    release = update
                }
                retryDelay = 60
                nextTry = .distantPast
                settings.set(Date(), forKey: "update.lastSuccess")
                if stage == nil {
                    try? FileManager.default.removeItem(at: cache)
                    changed?("current", current, "")
                } else {
                    reportReady()
                }
            } catch {
                nextTry = Date().addingTimeInterval(retryDelay)
                retryDelay = min(retryDelay * 2, 3600)
                if stage != nil {
                    reportReady()
                } else if case UpdateFailure.invalid = error {
                    changed?("invalid", current, "")
                } else if case UpdateFailure.incompatible = error {
                    changed?("incompatible", current, "")
                } else if case UpdateFailure.installation = error {
                    changed?("unprepared", current, "")
                } else {
                    changed?(downloaded || error is CocoaError ? "unprepared" : "failed", current, "")
                }
            }
        }
    }

    /// The new app from the installed one and what changed. Nil whenever that doesn't work: the whole package does.
    private func fromDifference(_ update: MacRelease, _ source: URL) async -> MacUpdateStage? {
        // Stays behind when this fails, or when the app doesn't live to the end of it: then not again for this version.
        let tried = cache.appendingPathComponent(update.sha256 + ".tried")
        guard let rebuild, let target = update.target, let difference = update.difference(from: current),
              !feed.hasBegun(update, in: cache), !FileManager.default.fileExists(atPath: tried.path) else { return nil }
        guard let file = try? await feed.fetch(difference, of: update, from: source, to: cache, progress: { [weak self] percent in
            await self?.progress(percent)
        }), (try? Data().write(to: tried)) != nil else { return nil }
        changed?("verifying", update.build, "")
        let app = app, build = current, cache = cache
        let stage = try? await Task.detached(priority: .utility) {
            try MacUpdateStage(app: app, current: build, next: update.build) { candidate in
                guard rebuild(app.path, file.path, difference.from_sha256, target.size, target.sha256, candidate.path, cache.path)
                else { throw UpdateFailure.invalid }
            }
        }.value
        if stage != nil { try? FileManager.default.removeItem(at: tried) }
        return stage
    }

    private func progress(_ percent: Int) {
        changed?("downloading", percent, "")
    }

    private func reportReady() {
        if let release { changed?("ready", release.build, release.notes) }
    }

    @objc public func approve(_ build: Int) -> Bool {
        guard !active && stage?.next == build && build > current else { return false }
        approved = true
        return true
    }

    @objc public func finish() {
        guard approved, let stage else {
            self.stage = nil
            return
        }
        defer { self.stage = nil }
        do {
            try stage.install(relaunch: MacUpdateStage.launch)
        } catch {
            settings.set(true, forKey: "update.rollback")
            settings.synchronize()
            if !MacUpdateStage.launch(app) { NSLog("SZ Chat could not restart after an update.") }
        }
    }
}
