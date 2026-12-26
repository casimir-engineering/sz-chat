import CryptoKit
import Foundation

enum UpdateFailure: Error {
    case invalid, unavailable, installation, incompatible
}

struct MacRelease: Decodable {
    struct Envelope: Decodable {
        let payload: Data
        let signature: Data
    }

    let schema: Int
    let platform: String
    let build: Int
    let version: String
    let size: Int
    let sha256: String
    let file: String
    let notes: String
    /// What changed since earlier builds, and what that leads to: the unpacked app. Apps before this one don't know them.
    private(set) var differences: [Difference] = []
    private(set) var target: Target?

    struct Difference: Decodable {
        let format: String
        let from: Int
        let from_sha256: String
        let size: Int
        let sha256: String
    }

    struct Target: Decodable {
        let size: Int
        let sha256: String
    }

    private struct Extras: Decodable {
        let deltas: [Difference]
        let target: Target
    }

    private enum CodingKeys: CodingKey {
        case schema, platform, build, version, size, sha256, file, notes
    }

    func difference(from build: Int) -> Difference? {
        differences.first {
            $0.from == build && $0.format == "zstd-patch-1" && (1..<size).contains($0.size) && Self.isDigest($0.sha256)
        }
    }

    private static func isDigest(_ text: String) -> Bool {
        text.utf8.count == 64 && text.utf8.allSatisfy { (48...57).contains($0) || (97...102).contains($0) }
    }

    static let maxManifest = 16 * 1024
    static let maxPackage = 256 * 1024 * 1024

    static func verify(_ data: Data, key: Data) throws -> MacRelease {
        let decoder = JSONDecoder()
        guard data.count <= maxManifest,
              let envelope = try? decoder.decode(Envelope.self, from: data),
              let verifier = try? P256.Signing.PublicKey(derRepresentation: key),
              let signature = try? P256.Signing.ECDSASignature(derRepresentation: envelope.signature),
              verifier.isValidSignature(signature, for: envelope.payload),
              var release = try? decoder.decode(Self.self, from: envelope.payload),
              release.schema == 1, release.platform == "macos-arm64",
              (1...Int(Int32.max)).contains(release.build),
              release.file == "\(release.build).zip",
              (1...maxPackage).contains(release.size),
              release.sha256.count == 64,
              release.sha256.utf8.allSatisfy({ (48...57).contains($0) || (97...102).contains($0) }),
              release.notes.unicodeScalars.count <= 1000, (1...64).contains(release.version.unicodeScalars.count),
              !release.version.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
              release.version.rangeOfCharacter(from: .controlCharacters) == nil
        else { throw UpdateFailure.invalid }
        // Only a shortcut: whatever is wrong with it, the whole package is still there.
        if let extras = try? decoder.decode(Extras.self, from: envelope.payload) {
            release.differences = extras.deltas
            release.target = extras.target
        }
        return release
    }

    func checkFile(_ archive: URL) throws {
        try UpdatePackage(name: file, size: size, sha256: sha256).check(archive)
    }
}

private final class UpdateTransport: NSObject, URLSessionDownloadDelegate {
    func urlSession(_ session: URLSession, task: URLSessionTask,
                    willPerformHTTPRedirection response: HTTPURLResponse,
                    newRequest request: URLRequest, completionHandler: @escaping (URLRequest?) -> Void) {
        completionHandler(nil)
    }

    func urlSession(_ session: URLSession, downloadTask: URLSessionDownloadTask,
                    didWriteData bytesWritten: Int64, totalBytesWritten: Int64,
                    totalBytesExpectedToWrite: Int64) {
        if totalBytesWritten > MacRelease.maxPackage || totalBytesExpectedToWrite > MacRelease.maxPackage {
            downloadTask.cancel()
        }
    }

    func urlSession(_ session: URLSession, downloadTask: URLSessionDownloadTask, didFinishDownloadingTo location: URL) {}
}

struct MacUpdateFeed: Sendable {
    let base: URL
    let key: Data
    private let relays: [URL]
    let session: URLSession

    init(base: URL, key: Data, relays: [URL] = []) {
        self.base = base
        self.key = key
        self.relays = relays
        let config = URLSessionConfiguration.ephemeral
        config.httpShouldSetCookies = false
        config.urlCredentialStorage = nil
        config.urlCache = nil
        config.timeoutIntervalForRequest = 12
        config.httpAdditionalHeaders = ["User-Agent": "SZChat-Updater"]
        self.session = URLSession(configuration: config, delegate: UpdateTransport(), delegateQueue: nil)
    }

    static let production = MacUpdateFeed(
        base: URL(string: "https://github.com/casimir-engineering/sz-chat/releases/latest/download/")!,
        key: Data(base64Encoded: "MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEw6/tX30nugT2QETh/Yifwnl21pIq8ots/CIJ135mHIR0J9jir6B1Ud4p3UdeNk9yKJKCLh2iLnAvJ7aVxa6sSw==")!,
        // Release mirrors from the signed Friends host list v4. Never follow
        // a peer-supplied host, redirect, path or version string.
        relays: [
            URL(string: "https://friends.meerkat.orgabots.com/sz-chat/")!,
            URL(string: "https://friends-iroh.numberslabs.com/sz-chat/")!,
        ]
    )

    static let asset = "SZChat-macos-arm64"
    static let repository = "/casimir-engineering/sz-chat/releases/download/"

    func permitted(_ url: URL, filename: String) -> Bool {
        guard let parts = URLComponents(url: url, resolvingAgainstBaseURL: true),
              parts.user == nil, parts.password == nil, parts.fragment == nil else { return false }
        let host = parts.host?.lowercased()
        let path = parts.percentEncodedPath
        #if SZCHAT_UPDATE_TESTS
        if base.host == "127.0.0.1", host == base.host, parts.scheme == "http", parts.port == base.port {
            return path.hasPrefix(Self.repository) || path.hasPrefix("/_github_asset/")
        }
        #endif
        guard parts.scheme == "https", parts.port == nil || parts.port == 443 else { return false }
        if host == "release-assets.githubusercontent.com" || host == "objects.githubusercontent.com" {
            return true
        }
        guard host == "github.com", path.hasPrefix(Self.repository), parts.query == nil else { return false }
        let tail = path.dropFirst(Self.repository.count).split(separator: "/", omittingEmptySubsequences: false)
        guard tail.count == 2, tail[1] == filename, !tail[0].isEmpty, tail[0] != ".", tail[0] != ".." else {
            return false
        }
        return tail[0].wholeMatch(of: #/[a-zA-Z0-9][a-zA-Z0-9._-]{0,95}/#) != nil
    }

    func redirect(_ response: URLResponse, from url: URL, filename: String, hop: Int,
                          pin: inout URL?) throws -> URL? {
        guard let http = response as? HTTPURLResponse, http.url == url else { throw UpdateFailure.invalid }
        guard [301, 302, 303, 307, 308].contains(http.statusCode) else { return nil }
        guard hop < 4, let location = http.value(forHTTPHeaderField: "Location"),
              let next = URL(string: location, relativeTo: url)?.absoluteURL,
              permitted(next, filename: filename) else { throw UpdateFailure.invalid }
        if next.host == base.host && next.path.hasPrefix(Self.repository) {
            let directory = next.deletingLastPathComponent()
            guard pin == nil || directory.path == pin?.path else { throw UpdateFailure.invalid }
            pin = directory
        }
        return next
    }

    private func mirrorArchive(_ root: URL, _ build: Int, _ name: String = Self.asset + ".zip") -> URL {
        root.appendingPathComponent("builds/\(build)/\(name)")
    }

    /// Whether some of the whole package is here already: then the rest of it follows.
    func hasBegun(_ release: MacRelease, in directory: URL) -> Bool {
        let part = directory.appendingPathComponent(release.sha256 + ".part")
        let list = directory.appendingPathComponent(release.sha256 + ".list")
        return (try? FileManager.default.attributesOfItem(atPath: part.path)[.size] as? Int) ?? 0 > 0
            || ((try? Data(contentsOf: list)) ?? Data()).contains { $0 != 0 }
    }

    /// The file with what changed, from the places where the whole package is.
    func fetch(_ difference: MacRelease.Difference, of release: MacRelease, from source: URL, to directory: URL,
               progress: @Sendable (Int) async -> Void) async throws -> URL {
        let name = "\(Self.asset)-from-\(difference.from).zst"
        let mirrors = relays.map { mirrorArchive($0, release.build, name) }
        // The manifest came from one of the mirrors, or from GitHub with the address of its release.
        let github = relays.contains { mirrorArchive($0, release.build) == source } ? base : source.deletingLastPathComponent()
        let package = UpdatePackage(name: name, size: difference.size, sha256: difference.sha256)
        let places = [(github.appendingPathComponent(name), false)] + mirrors.map { ($0, true) }
        guard case .whole(let file) = try await UpdatePieces(feed: self, package: package, places: places, directory: directory)
            .fetch(progress: progress) else { throw UpdateFailure.invalid }
        return file
    }

    func latest(minimum: Int = 0) async throws -> (MacRelease, URL) {
        var failure = UpdateFailure.unavailable
        for root in [base] + relays {
            try Task.checkCancellation()
            do {
                let result = try await manifest(root)
                guard result.0.build >= minimum else { throw UpdateFailure.invalid }
                return result
            } catch UpdateFailure.invalid {
                failure = .invalid
            } catch {
                try Task.checkCancellation()
            }
        }
        throw failure
    }

    private func manifest(_ root: URL) async throws -> (MacRelease, URL) {
        let mirror = root != base
        let filename = Self.asset + ".json"
        var url = (mirror ? root.appendingPathComponent("latest") : root).appendingPathComponent(filename)
        var source: URL?
        for hop in 0...4 {
            let (bytes, response) = try await session.bytes(for: URLRequest(url: url, timeoutInterval: 7))
            defer { bytes.task.cancel() }
            if !mirror, let next = try redirect(response, from: url, filename: filename, hop: hop, pin: &source) {
                url = next
                continue
            }
            guard response.url == url, (response as? HTTPURLResponse)?.statusCode == 200 else { throw UpdateFailure.unavailable }
            var data = Data()
            for try await byte in bytes {
                guard data.count < MacRelease.maxManifest else { throw UpdateFailure.invalid }
                data.append(byte)
            }
            let release = try MacRelease.verify(data, key: key)
            let archive = mirror ? mirrorArchive(root, release.build) : (source ?? base).appendingPathComponent(Self.asset + ".zip")
            return (release, archive)
        }
        throw UpdateFailure.invalid
    }

    private func range(from source: URL, mirror: Bool, requested: String?) async throws -> (URL, HTTPURLResponse) {
        var url = source
        var pin = source.path.hasPrefix(Self.repository) ? source.deletingLastPathComponent() : nil
        for hop in 0...4 {
            var request = URLRequest(url: url)
            request.setValue(requested, forHTTPHeaderField: "Range")
            request.setValue("identity", forHTTPHeaderField: "Accept-Encoding")
            let (tmp, response) = try await session.download(for: request)
            do {
                if !mirror, let next = try redirect(response, from: url, filename: Self.asset + ".zip", hop: hop, pin: &pin) {
                    try? FileManager.default.removeItem(at: tmp)
                    url = next
                    continue
                }
                guard let http = response as? HTTPURLResponse, http.url == url else { throw UpdateFailure.unavailable }
                return (tmp, http)
            } catch {
                try? FileManager.default.removeItem(at: tmp)
                throw error
            }
        }
        throw UpdateFailure.invalid
    }

    func download(_ release: MacRelease, from source: URL, to directory: URL, progress: @Sendable (Int) async -> Void) async throws -> URL {
        // Every candidate must supply this exact signed build, size and digest.
        // The relay cannot select the version during an interrupted download.
        let mirrors = relays.map { mirrorArchive($0, release.build) }
        let name = Self.asset + ".zip"
        guard mirrors.contains(source) || source == base.appendingPathComponent(name)
                || (source.host == base.host && permitted(source, filename: name)) else { throw UpdateFailure.invalid }
        let places = [source] + mirrors.filter { $0 != source }
        // GitHub's latest may be another version by now: that costs nothing here, a wrong answer only drops it.
        let sources = mirrors.contains(source) ? places + [base.appendingPathComponent(name)] : places
        let begun = directory.appendingPathComponent(release.sha256 + ".part")
        if (try? FileManager.default.attributesOfItem(atPath: begun.path)[.size] as? Int) ?? 0 == 0 {
            let package = UpdatePackage(name: name, size: release.size, sha256: release.sha256)
            let pieces = UpdatePieces(feed: self, package: package, places: sources.map { ($0, mirrors.contains($0)) }, directory: directory)
            if case .whole(let archive) = try await pieces.fetch(progress: progress) { return archive }
        }
        // One source after the other: a wrong one cannot spoil what another gives, and none needs to give parts. Once
        // begun, this goes on the next time, so that it gets to its end on a slow connection too.
        var failure = UpdateFailure.unavailable
        for url in places {
            try Task.checkCancellation()
            do {
                return try await transfer(release, from: url, mirror: mirrors.contains(url), to: directory, progress: progress)
            } catch UpdateFailure.invalid {
                failure = .invalid
            } catch UpdateFailure.unavailable {
                continue
            } catch is URLError {
                try Task.checkCancellation()
            }
        }
        throw failure
    }

    private func transfer(_ release: MacRelease, from source: URL, mirror: Bool, to directory: URL,
                          progress: @Sendable (Int) async -> Void) async throws -> URL {
        let files = FileManager.default
        try files.createDirectory(at: directory, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        let archive = directory.appendingPathComponent(release.sha256 + ".part")
        for item in try files.contentsOfDirectory(at: directory, includingPropertiesForKeys: nil)
            where item.pathExtension == "part" && item.lastPathComponent != archive.lastPathComponent {
            try? files.removeItem(at: item)
        }
        let fd = open(archive.path, O_WRONLY | O_CREAT | O_CLOEXEC | O_NOFOLLOW | O_NONBLOCK, 0o600)
        guard fd >= 0 else { throw UpdateFailure.installation }
        let output = FileHandle(fileDescriptor: fd, closeOnDealloc: true)
        var description = stat()
        guard fstat(fd, &description) == 0, description.st_mode & S_IFMT == S_IFREG,
              description.st_nlink == 1 else { throw UpdateFailure.installation }
        defer { try? output.close() }
        var offset = Int(try output.seekToEnd())
        var retryFull = false
        do {
            if offset > release.size {
                try output.truncate(atOffset: 0)
                try output.seek(toOffset: 0)
                offset = 0
            }
            var resumed = offset > 0
            while true {
                if offset == release.size {
                    try output.synchronize()
                    do {
                        try release.checkFile(archive)
                        return archive
                    } catch UpdateFailure.invalid where resumed {
                        // The prefix may have come from a blocked or corrupt
                        // source. Give this source one clean attempt.
                        try output.truncate(atOffset: 0)
                        try output.seek(toOffset: 0)
                        resumed = false
                        offset = 0
                    }
                }
                try Task.checkCancellation()
                let end = (retryFull ? release.size : min(offset + 4 * 1024 * 1024, release.size)) - 1
                let requested = retryFull ? nil : "bytes=\(offset)-\(end)"
                let (tmp, http) = try await range(from: source, mirror: mirror, requested: requested)
                defer { try? files.removeItem(at: tmp) }
                let bytes = try Data(contentsOf: tmp, options: .mappedIfSafe)
                switch http.statusCode {
                case 206 where http.value(forHTTPHeaderField: "Content-Range") == "bytes \(offset)-\(end)/\(release.size)"
                        && bytes.count == end - offset + 1:
                    break
                case 206, 416:
                    // A stale offset or a broken Range proxy gets one full GET.
                    guard !retryFull else { throw UpdateFailure.invalid }
                    try output.truncate(atOffset: 0)
                    try output.seek(toOffset: 0)
                    offset = 0
                    resumed = false
                    retryFull = true
                    continue
                case 200:
                    guard bytes.count == release.size else { throw UpdateFailure.invalid }
                    try output.truncate(atOffset: 0)
                    try output.seek(toOffset: 0)
                    offset = 0
                    resumed = false
                default:
                    throw UpdateFailure.unavailable
                }
                try output.write(contentsOf: bytes)
                offset += bytes.count
                await progress(offset * 100 / release.size)
            }
        } catch UpdateFailure.invalid {
            try? files.removeItem(at: archive)
            throw UpdateFailure.invalid
        }
    }
}
