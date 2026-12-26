import CryptoKit
import Foundation

/// The package while it is being fetched: at its full size from the start, with a list of how much of each piece has
/// arrived, so that a break costs nothing.
private actor UpdateFile {
    static let length = 4 * 1024 * 1024

    let size: Int
    private(set) var arrived: [Int]
    private var speeds: [Int: (began: ContinuousClock.Instant, bytes: Int)] = [:]
    private let output: FileHandle
    private let list: FileHandle

    init(_ archive: URL, _ notes: URL, size: Int) throws {
        self.size = size
        output = try Self.open(archive)
        list = try Self.open(notes)
        let count = (size + Self.length - 1) / Self.length
        let saved = [UInt8](try list.readToEnd() ?? Data())
        var arrived = stride(from: 0, to: saved.count - saved.count % 4, by: 4).map { at in
            saved[at ..< at + 4].reversed().reduce(0) { $0 << 8 | Int($1) }
        }
        let end = Int(try output.seekToEnd())
        let fits = saved.count == count * 4 && end == size
            && arrived.indices.allSatisfy { arrived[$0] <= min(Self.length, size - $0 * Self.length) }
        if !fits {
            arrived = [Int](repeating: 0, count: count)
            try list.truncate(atOffset: 0)
            try output.truncate(atOffset: 0)
            try output.truncate(atOffset: UInt64(size))
            try list.seek(toOffset: 0)
            try list.write(contentsOf: Data(count: count * 4))
        }
        self.arrived = arrived
    }

    private static func open(_ url: URL) throws -> FileHandle {
        let fd = Darwin.open(url.path, O_RDWR | O_CREAT | O_CLOEXEC | O_NOFOLLOW | O_NONBLOCK, 0o600)
        guard fd >= 0 else { throw UpdateFailure.installation }
        let file = FileHandle(fileDescriptor: fd, closeOnDealloc: true)
        var description = stat()
        guard fstat(fd, &description) == 0, description.st_mode & S_IFMT == S_IFREG,
              description.st_nlink == 1 else { throw UpdateFailure.installation }
        return file
    }

    func began(_ request: Int) {
        speeds[request] = (.now, 0)
    }

    func ended(_ request: Int) {
        speeds[request] = nil
    }

    /// Bytes a second and for how long.
    func speed(_ request: Int) -> (rate: Double, seconds: Double) {
        guard let speed = speeds[request] else { return (0, 0) }
        let seconds = max(0.001, (ContinuousClock.now - speed.began) / .seconds(1))
        return (Double(speed.bytes) / seconds, seconds)
    }

    /// False once the piece is complete. Two sources may be bringing the same one: what is there already stays.
    func take(_ data: ArraySlice<UInt8>, at place: Int, request: Int) throws -> Bool {
        speeds[request]?.bytes += data.count
        let piece = place / Self.length, start = piece * Self.length
        let known = start + arrived[piece], end = place + data.count
        if end > known {
            guard place <= known else { throw UpdateFailure.installation }
            try output.seek(toOffset: UInt64(known))
            try output.write(contentsOf: Data(data.dropFirst(known - place)))
            arrived[piece] = end - start
            try list.seek(toOffset: UInt64(piece * 4))
            try list.write(contentsOf: withUnsafeBytes(of: UInt32(end - start).littleEndian) { Data($0) })
        }
        return arrived[piece] < min(Self.length, size - start)
    }

    func close() throws {
        try output.synchronize()
        try output.close()
        try list.close()
    }
}

/// A file to fetch: the whole package, or what changed since an earlier build.
struct UpdatePackage {
    let name: String
    let size: Int
    let sha256: String

    func check(_ file: URL) throws {
        let bytes = try Data(contentsOf: file, options: .mappedIfSafe)
        guard bytes.count == size,
              SHA256.hash(data: bytes).map({ String(format: "%02x", $0) }).joined() == sha256
        else { throw UpdateFailure.invalid }
    }
}

/// Fetches the package of an update from GitHub and both mirrors at once. Whoever has finished a piece gets the next one,
/// so a slow source holds up nobody. Android and Windows follow the same rules.
/// Nothing here is trusted: the whole file is checked against the signed manifest at the end.
struct UpdatePieces {
    enum Result {
        case whole(URL)
        /// The file was wrong, or no source gives parts of it. The way with one source at a time may still work.
        case unusable
    }

    private struct Source {
        let place: URL
        let mirror: Bool
        var found: URL?
        var busy = 0
        var most = 1
        var rate: Double?
        var failures = 0
        var lastFailure = -1
        var rest = ContinuousClock.now
        var dropped = false
    }

    private struct Request {
        let source: Int
        let piece: Int
        let work: Task<URL, Error>
    }

    let feed: MacUpdateFeed
    let package: UpdatePackage
    let places: [(url: URL, mirror: Bool)]
    let directory: URL

    func fetch(progress: @Sendable (Int) async -> Void) async throws -> Result {
        let files = FileManager.default
        let archive = directory.appendingPathComponent(package.sha256 + ".pieces")
        let list = directory.appendingPathComponent(package.sha256 + ".list")
        try files.createDirectory(at: directory, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        for item in try files.contentsOfDirectory(at: directory, includingPropertiesForKeys: nil)
            where ["part", "pieces", "list"].contains(item.pathExtension)
                && item.deletingPathExtension().lastPathComponent != package.sha256 {
            try? files.removeItem(at: item)
        }
        let file = try UpdateFile(archive, list, size: package.size)
        guard try await gather(file, progress) else { return .unusable }
        try await file.close()
        do {
            try package.check(archive)
            return .whole(archive)
        } catch UpdateFailure.invalid {
            try? files.removeItem(at: archive)
            try? files.removeItem(at: list)
            return .unusable
        }
    }

    /// True once every piece is there, false when no source gives parts of the file.
    private func gather(_ file: UpdateFile, _ progress: @Sendable (Int) async -> Void) async throws -> Bool {
        let name = package.name, size = package.size, length = UpdateFile.length
        let before = await file.arrived.reduce(0, +)
        var sources = places.map { Source(place: $0.url, mirror: $0.mirror) }
        var requests: [Int: Request] = [:]
        var number = 0, shown = 0
        var refused = false

        /// The first piece nobody is fetching. When there is none, the one with the longest wait, if this source would
        /// bring the rest of it sooner.
        func next(for source: Int, _ missing: [Int: Int]) async -> Int? {
            let taken = Dictionary(grouping: requests) { $0.value.piece }
            if let piece = missing.keys.sorted().first(where: { taken[$0] == nil }) { return piece }
            var best: (piece: Int, wait: Double)?
            for (piece, bytes) in missing {
                guard let askers = taken[piece], !askers.contains(where: { $0.value.source == source }) else { continue }
                var wait = Double.infinity
                for (id, request) in askers {
                    let now = await file.speed(id)
                    // Only just asked: by what its source did before, and left alone when that is unknown.
                    let rate = now.seconds < 3 ? max(now.rate, sources[request.source].rate ?? .infinity) : now.rate
                    wait = min(wait, rate > 0 ? Double(bytes) / rate : .infinity)
                }
                let own = sources[source].rate.map { $0 > 0 ? Double(bytes) / $0 : .infinity } ?? 0
                if wait > 3, own < wait, wait > best?.wait ?? 0 { best = (piece, wait) }
            }
            return best?.piece
        }

        return try await withThrowingTaskGroup(of: (Int, Swift.Result<URL, Error>)?.self) { group in
            defer { group.cancelAll() }
            func tick() {
                group.addTask {
                    try await Task.sleep(for: .seconds(1))
                    return nil
                }
            }
            tick()
            while true {
                try Task.checkCancellation()
                let arrived = await file.arrived
                let missing = Dictionary(uniqueKeysWithValues: arrived.indices.compactMap { piece in
                    let rest = min(length, size - piece * length) - arrived[piece]
                    return rest > 0 ? (piece, rest) : nil
                })
                let percent = arrived.reduce(0, +) * 100 / size
                if percent > shown {
                    shown = percent
                    await progress(percent)
                }
                if missing.isEmpty { return true }
                for round in 1...2 {
                    for index in sources.indices where !sources[index].dropped && sources[index].rest <= .now
                        && sources[index].busy < min(round, sources[index].most) {
                        guard let piece = await next(for: index, missing) else { continue }
                        let source = sources[index], id = number, feed = feed
                        let start = piece * length + arrived[piece], end = min((piece + 1) * length, size)
                        await file.began(id)
                        let work = Task {
                            try await feed.part(start ..< end, of: size, named: name, from: source.place, mirror: source.mirror,
                                                found: source.found) { try await file.take($0, at: $1, request: id) }
                        }
                        number += 1
                        requests[id] = Request(source: index, piece: piece, work: work)
                        sources[index].busy += 1
                        group.addTask {
                            await withTaskCancellationHandler { (id, await work.result) } onCancel: { work.cancel() }
                        }
                    }
                }
                if requests.isEmpty && sources.allSatisfy(\.dropped) {
                    if refused && arrived.reduce(0, +) == before { return false }
                    throw UpdateFailure.unavailable
                }
                guard let event = try await group.next(), let (id, result) = event else {
                    tick()
                    continue
                }
                guard let request = requests.removeValue(forKey: id) else { continue }
                let index = request.source, speed = await file.speed(id)
                await file.ended(id)
                sources[index].busy -= 1
                switch result {
                case .success(let found):
                    sources[index].found = found
                    sources[index].most = 2
                    sources[index].failures = 0
                    sources[index].rate = speed.rate
                    for other in requests.values where other.piece == request.piece { other.work.cancel() }
                case .failure(let error) where error is CancellationError || (error as? URLError)?.code == .cancelled:
                    // Another source was faster with this piece.
                    sources[index].rate = speed.rate
                case .failure(UpdateFailure.installation):
                    throw UpdateFailure.installation
                case .failure(let error as CocoaError):
                    throw error
                case .failure(UpdateFailure.invalid):
                    refused = true
                    sources[index].dropped = true
                case .failure(UpdateFailure.unavailable):
                    sources[index].dropped = true
                case .failure:
                    // Requests that broke together are one failure.
                    guard id > sources[index].lastFailure else { break }
                    sources[index].found = nil
                    sources[index].most = 1
                    sources[index].lastFailure = number - 1
                    sources[index].rest = .now + .seconds(1)
                    sources[index].failures += 1
                    sources[index].dropped = sources[index].failures == 2
                }
            }
        }
    }
}

extension MacUpdateFeed {
    /// Gives the bytes of one piece to `take` as they come, until it has enough. Throws `invalid` for an answer that is not
    /// exactly what was asked for, `unavailable` for a source without this file, and anything else for a connection that
    /// broke or stood still. Returns where GitHub's redirects ended, for the next piece.
    fileprivate func part(_ wanted: Range<Int>, of size: Int, named name: String, from place: URL, mirror: Bool, found: URL?,
                          take: (ArraySlice<UInt8>, Int) async throws -> Bool) async throws -> URL {
        if let found, found != place {
            // GitHub's own address of the file is only good for a while.
            do {
                return try await part(wanted, of: size, named: name, from: found, mirror: true, take: take)
            } catch UpdateFailure.invalid {
            } catch UpdateFailure.unavailable {}
        }
        return try await part(wanted, of: size, named: name, from: place, mirror: mirror, take: take)
    }

    private func part(_ wanted: Range<Int>, of size: Int, named name: String, from place: URL, mirror: Bool,
                      take: (ArraySlice<UInt8>, Int) async throws -> Bool) async throws -> URL {
        let last = wanted.upperBound - 1
        var url = place
        var pin = place.path.hasPrefix(Self.repository) ? place.deletingLastPathComponent() : nil
        for hop in 0...4 {
            var request = URLRequest(url: url, timeoutInterval: 10)
            request.setValue("bytes=\(wanted.lowerBound)-\(last)", forHTTPHeaderField: "Range")
            request.setValue("identity", forHTTPHeaderField: "Accept-Encoding")
            let (bytes, response) = try await session.bytes(for: request)
            defer { bytes.task.cancel() }
            if !mirror, let next = try redirect(response, from: url, filename: name, hop: hop, pin: &pin) {
                url = next
                continue
            }
            guard let http = response as? HTTPURLResponse, http.url == url,
                  [200, 206, 416].contains(http.statusCode) else { throw UpdateFailure.unavailable }
            guard http.statusCode == 206,
                  http.value(forHTTPHeaderField: "Content-Range") == "bytes \(wanted.lowerBound)-\(last)/\(size)"
            else { throw UpdateFailure.invalid }
            var place = wanted.lowerBound
            var block = [UInt8]()
            block.reserveCapacity(64 * 1024)
            do {
                for try await byte in bytes {
                    guard place + block.count < wanted.upperBound else { throw UpdateFailure.invalid }
                    block.append(byte)
                    if block.count == 64 * 1024 {
                        guard try await take(block[...], place) else { return url }
                        place += block.count
                        block.removeAll(keepingCapacity: true)
                    }
                }
            } catch let error as URLError {
                if !block.isEmpty { _ = try await take(block[...], place) }
                throw error
            }
            if !block.isEmpty { _ = try await take(block[...], place) }
            guard place + block.count == wanted.upperBound else { throw URLError(.networkConnectionLost) }
            return url
        }
        throw UpdateFailure.invalid
    }
}
