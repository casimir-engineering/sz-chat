import SwiftUI

// What the Assistant does with the app itself, and a folder's mute.
extension AgentHands {
    func newest() async -> JSON {
        let updates = AppUpdates.shared
        var told: JSON = ["installed":"\(updates.version) (\(updates.build))"]
        switch updates.channel {
        case .testFlight: told["note"] = "New versions come through the TestFlight app. You can’t look for them from here."; return told
        case .development: told["note"] = "New versions of this build are installed from a Mac."; return told
        default: break
        }
        #if SZ_ADHOC
        if updates.channel == .adHoc { await updates.refresh(manual:true) } else { updates.check(manual:true) }
        var next = updates.upgrade?.label
        #else
        updates.check(manual:true)
        var next: String?
        #endif
        // It may be looking already.
        for _ in 0..<150 where updates.checking { try? await Task.sleep(for:.milliseconds(200)) }
        #if SZ_ADHOC
        next = updates.upgrade?.label
        #endif
        next = next ?? updates.release?.version
        if let next {
            told["newest"] = next
            told["note"] = "Offer to open the page updates, where the person installs it."
        } else { told["result"] = updates.failed || updates.checking ? "It couldn’t be looked up. Try again later." : "This is the newest version." }
        return told
    }

    func feedback(_ words: String) throws -> Prepared {
        let words = words.trimmingCharacters(in:.whitespacesAndNewlines)
        guard !words.isEmpty else { throw ToolFailure("Give the text.") }
        guard Feedback.shared.draft == nil else { throw ToolFailure("The person has another feedback open that isn’t sent yet. It must be sent or closed first.") }
        return Prepared { Outcome(told:["opens_after_your_answer":true],page:AgentPage(name:"feedback",words:words)) }
    }

    func muteFolder(_ folder: ChatFolder, _ muted: Bool, hours: Int?) throws -> Prepared {
        guard core.mutesFolders else { throw ToolFailure("Folders can’t be muted here yet.") }
        let until = muted ? hours.map { Date().addingTimeInterval(Double($0) * 3600) } : nil
        if folder.muted == muted, !muted || until == nil && folder.mutedUntil == nil {
            var told: JSON = ["done":true,"note":"Nothing had to change."]
            if !muted, let around = folder.mutedIn, let name = core.folderBook?.folder(around)?.name { told["note"] = "It is muted with the folder “\(name)” around it." }
            return Prepared { Outcome(told:told) }
        }
        return Prepared {
            try await self.set(folder.id,muted,until)
            let time = muted ? hours.map { $0 == 1 ? " for 1 hour" : " for \($0) hours" } ?? "" : ""
            return Outcome(line:(muted ? "Muted" : "Unmuted") + " the folder “\(folder.name)”" + time,undo:{
                // Only if the person hasn't changed it since. The library keeps the end in whole milliseconds.
                await withCheckedContinuation { next in self.core.refreshFolders { next.resume() } }
                let end = until?.timeIntervalSince1970 ?? 0
                guard let now = self.core.folderBook?.folder(folder.id), now.muted == muted,
                      abs((now.mutedUntil?.timeIntervalSince1970 ?? 0) - end) < 1 else { throw ToolFailure("The folder has changed since.") }
                // An end that has passed meanwhile: heard again.
                let over = folder.mutedUntil.map { $0 <= Date() } ?? false
                try await self.set(folder.id,folder.muted && !over,over ? nil : folder.mutedUntil)
            })
        }
    }

    private func set(_ folder: String, _ muted: Bool, _ until: Date?) async throws {
        try await withCheckedThrowingContinuation { (next: CheckedContinuation<Void,Error>) in
            core.muteFolder(folder,muted,until:until,failure:{ next.resume(throwing:Friends.Refusal(code:"failed")) }) { next.resume() }
        }
    }
}
