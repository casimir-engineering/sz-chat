import Foundation

enum PrivateMedia {
    enum Kind: Equatable { case photo, voice, video, text }
    static let photos = ["png", "jpg", "jpeg", "webp", "heic", "heif", "gif"]
    static let videos = ["mov", "mp4", "m4v"]
    static let texts = ["txt", "md", "csv", "json", "log"]
    static let formats = photos + videos + texts + ["m4a"]
    static let limit = 500_000_000

    static var root: URL {
        FileManager.default.urls(for:.applicationSupportDirectory, in:.userDomainMask)[0]
            .appendingPathComponent("Friends", isDirectory:true)
    }

    /// Copies of what is sent. The library has a folder “outgoing” of its own beside it, which the simulator’s disk
    /// can’t tell from “Outgoing”.
    #if targetEnvironment(simulator)
    static let outgoing = "OutgoingCopies"
    #else
    static let outgoing = "Outgoing"
    #endif

    /// Whoever sends something may lock the iPhone at once, and it has to be readable until it is on its way. For a file
    /// in a folder of its own, before the library gets it.
    static func keepReadable(_ file: URL) {
        #if os(iOS)
        for path in [file.deletingLastPathComponent().path,file.path] {
            try? FileManager.default.setAttributes([.protectionKey:FileProtectionType.completeUntilFirstUserAuthentication], ofItemAtPath:path)
        }
        #endif
    }

    /// Folders with files of conversations. Nothing else in the app’s storage is ever shown or shared.
    static func directory(of path: String) -> URL? {
        let file = URL(fileURLWithPath:path).resolvingSymlinksInPath().path
        return ["received", outgoing, "feedback", "stickers"].map { root.appendingPathComponent($0) }.first {
            file.hasPrefix($0.resolvingSymlinksInPath().path + "/")
        }
    }

    static func shows(_ path: String) -> Bool {
        directory(of:path).flatMap { inspect(URL(fileURLWithPath:path),below:$0) } != nil
    }

    static func inspect(_ file: URL, below directory: URL) -> Kind? {
        guard file.isFileURL, file.resolvingSymlinksInPath().path.hasPrefix(directory.resolvingSymlinksInPath().path + "/"),
              let attrs = try? file.resourceValues(forKeys:[.isRegularFileKey, .fileSizeKey, .isSymbolicLinkKey]),
              attrs.isRegularFile == true, attrs.isSymbolicLink != true, let size = attrs.fileSize,
              size > 0 && size <= limit else { return nil }
        let ext = file.pathExtension.lowercased()
        if videos.contains(ext) {
            // Only local ISO base media. Reject renamed playlists before invoking AVFoundation.
            guard let handle = try? FileHandle(forReadingFrom:file) else { return nil }
            defer { try? handle.close() }
            guard let bytes = try? handle.read(upToCount:12), bytes.count == 12,
                  bytes[4..<8] == Data("ftyp".utf8) else { return nil }
            return .video
        }
        guard size <= 32 * 1024 * 1024 else { return nil }
        if photos.contains(ext) { return .photo }
        if texts.contains(ext) { return .text }
        return ext == "m4a" ? .voice : nil
    }
}

/// A new item has an isolated private folder and is removed if its preview is dismissed.
/// A confirmed send moves the folder to the helper's persistent outgoing area.
final class PendingMedia: Identifiable, @unchecked Sendable {
    let id = UUID()
    let url: URL
    static var staging: URL { PrivateMedia.root.appendingPathComponent("Composer", isDirectory:true) }
    enum Failure: Error { case unsupported }

    init(name: String) throws {
        let folder = Self.staging.appendingPathComponent(id.uuidString, isDirectory:true)
        url = folder.appendingPathComponent(name)
        try FileManager.default.createDirectory(at:folder, withIntermediateDirectories:true)
        #if os(iOS)
        try FileManager.default.setAttributes([.protectionKey: FileProtectionType.complete], ofItemAtPath:folder.path)
        #endif
    }

    convenience init(importing file: URL) throws {
        let ext = file.pathExtension.lowercased()
        let isVideo = PrivateMedia.videos.contains(ext)
        guard isVideo || PrivateMedia.photos.contains(ext) else { throw Failure.unsupported }
        let attrs = try file.resourceValues(forKeys:[.isRegularFileKey, .isSymbolicLinkKey, .fileSizeKey])
        guard file.isFileURL, attrs.isRegularFile == true, attrs.isSymbolicLink != true,
              let size = attrs.fileSize, size > 0 && size <= PrivateMedia.limit else { throw Failure.unsupported }
        try self.init(name:(isVideo ? "Video." : "Photo.") + ext)
        try FileManager.default.copyItem(at:file, to:url)
        #if os(iOS)
        try FileManager.default.setAttributes([.protectionKey:FileProtectionType.complete], ofItemAtPath:url.path)
        #endif
        guard MediaPlace.remove(from:url), PrivateMedia.inspect(url, below:Self.staging) != nil else { throw Failure.unsupported }
    }

    /// The photo or video as it is, or else a copy as JPEG for a photo of a kind or size that can’t be sent.
    static func opening(_ file: URL) -> PendingMedia? {
        if let whole = try? PendingMedia(importing:file) { return whole }
        guard let bytes = SmallPicture.fitting(file,limit:8 * 1024 * 1024), let made = try? PendingMedia(name:"Photo.jpg"),
              (try? bytes.write(to:made.url,options:[.atomic,.completeFileProtection])) != nil else { return nil }
        return made
    }

    func commit() throws -> URL {
        guard PrivateMedia.inspect(url, below:Self.staging) != nil else { throw Failure.unsupported }
        let destination = PrivateMedia.root.appendingPathComponent(PrivateMedia.outgoing, isDirectory:true)
        try FileManager.default.createDirectory(at:destination, withIntermediateDirectories:true)
        let folder = destination.appendingPathComponent(id.uuidString)
        try FileManager.default.moveItem(at:url.deletingLastPathComponent(), to:folder)
        let file = folder.appendingPathComponent(url.lastPathComponent)
        PrivateMedia.keepReadable(file)
        return file
    }

    deinit { try? FileManager.default.removeItem(at:url.deletingLastPathComponent()) }
}
