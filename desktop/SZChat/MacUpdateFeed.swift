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

    static let maxManifest = 16 * 1024
    static let maxPackage = 256 * 1024 * 1024

    static func verify(_ data: Data, key: Data) throws -> MacRelease {
        let decoder = JSONDecoder()
        guard data.count <= maxManifest,
              let envelope = try? decoder.decode(Envelope.self, from: data),
              let verifier = try? P256.Signing.PublicKey(derRepresentation: key),
              let signature = try? P256.Signing.ECDSASignature(derRepresentation: envelope.signature),
              verifier.isValidSignature(signature, for: envelope.payload),
              let release = try? decoder.decode(Self.self, from: envelope.payload),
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
        return release
    }

    func checkFile(_ archive: URL) throws {
        let bytes = try Data(contentsOf: archive, options: .mappedIfSafe)
        guard bytes.count == size,
              SHA256.hash(data: bytes).map({ String(format: "%02x", $0) }).joined() == sha256
        else { throw UpdateFailure.invalid }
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
    private let session: URLSession

    init(base: URL, key: Data) {
        self.base = base
        self.key = key
        let config = URLSessionConfiguration.ephemeral
        config.httpShouldSetCookies = false
        config.urlCredentialStorage = nil
        config.urlCache = nil
        config.timeoutIntervalForRequest = 75
        self.session = URLSession(configuration: config, delegate: UpdateTransport(), delegateQueue: nil)
    }

    static let production = MacUpdateFeed(
        base: URL(string: "https://github.com/casimir-engineering/sz-chat/releases/latest/download/")!,
        key: Data(base64Encoded: "MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEw6/tX30nugT2QETh/Yifwnl21pIq8ots/CIJ135mHIR0J9jir6B1Ud4p3UdeNk9yKJKCLh2iLnAvJ7aVxa6sSw==")!
    )

    private static let asset = "SZChat-macos-arm64"
    private static let repository = "/casimir-engineering/sz-chat/releases/download/"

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

    private func redirect(_ response: URLResponse, from url: URL, filename: String, hop: Int,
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

    func latest() async throws -> (MacRelease, URL) {
        let filename = Self.asset + ".json"
        var url = base.appendingPathComponent(filename)
        var source: URL?
        for hop in 0...4 {
            let (bytes, response) = try await session.bytes(from: url)
            defer { bytes.task.cancel() }
            if let next = try redirect(response, from: url, filename: filename, hop: hop, pin: &source) {
                url = next
                continue
            }
            guard (response as? HTTPURLResponse)?.statusCode == 200 else { throw UpdateFailure.unavailable }
            var data = Data()
            for try await byte in bytes {
                guard data.count < MacRelease.maxManifest else { throw UpdateFailure.invalid }
                data.append(byte)
            }
            return (try MacRelease.verify(data, key: key), (source ?? base).appendingPathComponent(Self.asset + ".zip"))
        }
        throw UpdateFailure.invalid
    }

    private func range(from source: URL, requested: String?) async throws -> (URL, HTTPURLResponse) {
        var url = source
        var pin = source.path.hasPrefix(Self.repository) ? source.deletingLastPathComponent() : nil
        for hop in 0...4 {
            var request = URLRequest(url: url)
            request.setValue(requested, forHTTPHeaderField: "Range")
            request.setValue("identity", forHTTPHeaderField: "Accept-Encoding")
            let (tmp, response) = try await session.download(for: request)
            do {
                if let next = try redirect(response, from: url, filename: Self.asset + ".zip", hop: hop, pin: &pin) {
                    try? FileManager.default.removeItem(at: tmp)
                    url = next
                    continue
                }
                guard let http = response as? HTTPURLResponse else { throw UpdateFailure.unavailable }
                return (tmp, http)
            } catch {
                try? FileManager.default.removeItem(at: tmp)
                throw error
            }
        }
        throw UpdateFailure.invalid
    }

    func download(_ release: MacRelease, from source: URL, to directory: URL, progress: @Sendable (Int) async -> Void) async throws -> URL {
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
            guard offset <= release.size else { throw UpdateFailure.invalid }
            while offset < release.size {
                try Task.checkCancellation()
                let end = (retryFull ? release.size : min(offset + 4 * 1024 * 1024, release.size)) - 1
                let requested = retryFull ? nil : "bytes=\(offset)-\(end)"
                let (tmp, http) = try await range(from: source, requested: requested)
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
                    retryFull = true
                    continue
                case 200:
                    guard bytes.count == release.size else { throw UpdateFailure.invalid }
                    try output.truncate(atOffset: 0)
                    try output.seek(toOffset: 0)
                    offset = 0
                default:
                    throw UpdateFailure.unavailable
                }
                try output.write(contentsOf: bytes)
                offset += bytes.count
                await progress(offset * 100 / release.size)
            }
            try output.synchronize()
            try release.checkFile(archive)
        } catch UpdateFailure.invalid {
            try? files.removeItem(at: archive)
            throw UpdateFailure.invalid
        }
        return archive
    }
}
