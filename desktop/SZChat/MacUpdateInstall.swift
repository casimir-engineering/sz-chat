import Foundation
import Security

final class MacUpdateStage {
    let app: URL
    let candidate: URL
    let current: Int
    let next: Int
    private var preserve = false

    /// Puts the new app, not yet checked, into the place it is given.
    typealias Unpack = (URL) throws -> Void

    convenience init(app: URL, current: Int, release: MacRelease, archive: URL) throws {
        try release.checkFile(archive)
        try self.init(app: app, current: current, next: release.build) { candidate in
            let extract = Process()
            extract.executableURL = URL(fileURLWithPath: "/usr/bin/ditto")
            extract.arguments = ["-x", "-k", archive.path, candidate.deletingLastPathComponent().path]
            try extract.run()
            extract.waitUntilExit()
            guard extract.terminationStatus == 0 else { throw UpdateFailure.invalid }
        }
    }

    init(app: URL, current: Int, next: Int, unpack: Unpack) throws {
        let files = FileManager.default
        self.app = app
        self.current = current
        self.next = next
        guard next > current, Self.build(app) == current else { throw UpdateFailure.invalid }
        let directory = try files.url(for: .itemReplacementDirectory, in: .userDomainMask,
                                      appropriateFor: app, create: true).resolvingSymlinksInPath()
        candidate = directory.appendingPathComponent("SZ Chat.app")
        do {
            try unpack(candidate)
            try validate()
        } catch {
            try? files.removeItem(at: directory)
            throw error
        }
    }

    deinit {
        if !preserve { try? FileManager.default.removeItem(at: candidate.deletingLastPathComponent()) }
    }

    static func metadata(_ app: URL) -> [String: Any]? {
        guard let data = try? Data(contentsOf: app.appendingPathComponent("Contents/Info.plist")) else { return nil }
        return (try? PropertyListSerialization.propertyList(from: data, format: nil)) as? [String: Any]
    }

    static func build(_ app: URL) -> Int? {
        (metadata(app)?["CFBundleVersion"] as? String).flatMap(Int.init)
    }

    private static func signedCode(_ path: URL, matching requirement: SecRequirement? = nil) throws -> SecStaticCode {
        var code: SecStaticCode?
        let flags = SecCSFlags(rawValue: kSecCSStrictValidate | kSecCSCheckAllArchitectures | kSecCSCheckNestedCode)
        guard path.resolvingSymlinksInPath().path == path.standardizedFileURL.path,
              SecStaticCodeCreateWithPath(path as CFURL, [], &code) == errSecSuccess,
              let code, SecStaticCodeCheckValidity(code, flags, requirement) == errSecSuccess
        else { throw UpdateFailure.invalid }
        return code
    }

    private func validate() throws {
        guard Self.build(app) == current, Self.build(candidate) == next,
              let info = Self.metadata(candidate), info["CFBundleExecutable"] as? String == "SZ Chat",
              info["CFBundleIdentifier"] as? String == "app.shenzhen.szchat"
        else { throw UpdateFailure.invalid }
        if let minimum = info["LSMinimumSystemVersion"] as? String {
            let os = ProcessInfo.processInfo.operatingSystemVersion
            let installed = "\(os.majorVersion).\(os.minorVersion).\(os.patchVersion)"
            guard installed.compare(minimum, options: .numeric) != .orderedAscending
            else { throw UpdateFailure.incompatible }
        }
        var team: String?
        for suffix in ["", "Contents/MacOS/szchat-helper"] {
            let existing = try Self.signedCode(app.appendingPathComponent(suffix))
            var requirement: SecRequirement?
            var details: CFDictionary?
            guard SecCodeCopySigningInformation(existing, SecCSFlags(rawValue: kSecCSSigningInformation), &details) == 0,
                  let values = details as? [String: Any], let signer = values[kSecCodeInfoTeamIdentifier as String] as? String,
                  !signer.isEmpty, team == nil || team == signer,
                  SecCodeCopyDesignatedRequirement(existing, [], &requirement) == 0, let requirement
            else { throw UpdateFailure.invalid }
            team = signer
            _ = try Self.signedCode(candidate.appendingPathComponent(suffix), matching: requirement)
        }
    }

    func install(relaunch: (URL) -> Bool) throws {
        try validate()
        guard renamex_np(candidate.path, app.path, UInt32(RENAME_SWAP)) == 0 else { throw UpdateFailure.installation }
        guard relaunch(app) else {
            if renamex_np(candidate.path, app.path, UInt32(RENAME_SWAP)) != 0 {
                preserve = true
            }
            throw UpdateFailure.installation
        }
    }

    static func launch(_ app: URL) -> Bool {
        let child = Process()
        child.executableURL = app.appendingPathComponent("Contents/MacOS/SZ Chat")
        do { try child.run() } catch { return false }
        for _ in 0..<30 {
            Thread.sleep(forTimeInterval: 0.1)
            if !child.isRunning { return false }
        }
        return true
    }
}
