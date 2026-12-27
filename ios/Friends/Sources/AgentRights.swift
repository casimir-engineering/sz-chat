import CryptoKit
import Foundation

// The library keeps an agent's access for the person's own chats only and refuses those of linked apps, so that agents
// from outside never get them. What the Assistant here may read of them is kept on this phone, sealed.

/// What the agent of this app may do beyond the access that the library keeps.
@MainActor struct AgentRights {
    /// Whether "All chats", or a folder, also means the chats of linked apps.
    enum Reach: String, Codable { case unasked, yes, no }
    struct Kept: Codable, Equatable {
        /// The access was given for names and whole conversations. Before that it was less.
        var reads = false
        var linked = Reach.unasked
        /// Chats of linked apps that were chosen one by one.
        var chats = Set<String>()
        /// What the person turned off, see `AgentAbility`. Nil in what earlier versions saved.
        var off: Set<String>?
        /// It may search the web without asking.
        var searches: Bool?
    }
    private let vault: LocalVault?
    private let agent: String
    private(set) var kept: Kept
    /// It is there but can't be read now, as while the phone is locked. Then nothing counts as allowed, and nothing is saved over it.
    private let closed: Bool

    init(_ core: Friends, _ agent: String) {
        vault = core.vault
        self.agent = agent
        let file = core.vault?.rightsFile(agent), there = file.map { FileManager.default.fileExists(atPath:$0.path) } ?? false
        closed = there && file.flatMap { try? Data(contentsOf:$0) } == nil
        // A damaged one must not turn anything on again. The person can, in the settings.
        kept = (try? core.vault?.rights(agent)) ?? Kept(off:there ? Set(AgentAbility.allCases.map(\.rawValue)) : nil)
    }

    var off: Set<String> { closed ? Set(AgentAbility.allCases.map(\.rawValue)) : kept.off ?? [] }

    var searches: Bool { !closed && kept.searches == true }

    /// False if it couldn't be saved.
    mutating func set(_ off: Set<String>, searches: Bool = false) -> Bool {
        change { $0.off = off.isEmpty ? nil : off; $0.searches = searches ? true : nil }
    }

    /// False if it couldn't be saved. Then nothing changed.
    @discardableResult mutating func change(_ edit: (inout Kept) -> Void) -> Bool {
        var next = kept
        edit(&next)
        guard next != kept else { return true }
        guard !closed, let vault, (try? vault.keep(next,agent)) != nil else { return false }
        kept = next
        return true
    }

    /// What the agent may read until that is changed, with the chats of linked apps that were chosen one by one.
    func whole(_ scope: AssistantContext) -> AssistantContext {
        guard !kept.chats.isEmpty else { return scope }
        var all = scope
        all.selected.formUnion(kept.chats)
        all.titles = true
        all.excerpts = true
        return all
    }

    /// `scope` in words, for the person.
    func summary(_ scope: AssistantContext, _ core: Friends) -> String {
        guard scope.all, kept.linked != .yes, !core.linkedRows.isEmpty else { return scope.summary }
        let few = named(core)
        return few == 0 ? "all chats except your linked apps" : "all chats, but only \(few) from your linked apps"
    }

    /// The chats of linked apps that were chosen one by one and are still there.
    func named(_ core: Friends) -> Int {
        kept.chats.isEmpty ? 0 : core.assistant.chats(core).filter { kept.chats.contains($0.id) }.count
    }

    /// What an agent can read, for the person. `on`: once reading is turned on.
    static func reading(_ core: Friends, _ agent: AssistantProfile, on: Bool = false) -> String {
        let rights = AgentRights(core,agent.id)
        guard on || rights.can(.read) else { return "Can’t read your chats" }
        let scope = rights.whole(agent.scope).live(core)
        let chats = rights.summary(scope,core)
        if !scope.coversChats || !scope.titles && !scope.excerpts { return "Can’t read your chats" }
        if rights.kept.reads { return "Can read: \(chats), until you turn it off" }
        return scope.titles ? "Can see the names of: " + chats : "Can’t read your chats"
    }
}

extension AssistantContext {
    /// Without the chats and folders that are gone, and the chats the Assistant is not for.
    @MainActor func live(_ core: Friends) -> AssistantContext {
        guard let book = core.folderBook, !core.list.isEmpty else { return self }
        var now = self
        now.folderIDs.formIntersection(book.folders.map(\.id))
        now.selected = selected.filter { core.shows($0) && !core.leftAlone($0) }
        return now
    }
}

extension LocalVault {
    func rightsFile(_ agent: String) -> URL { conversation(agent).appendingPathExtension("access") }

    func rights(_ agent: String) throws -> AgentRights.Kept {
        let box = try AES.GCM.SealedBox(combined:Data(contentsOf:rightsFile(agent)))
        return try JSONDecoder().decode(AgentRights.Kept.self,from:AES.GCM.open(box,using:key,authenticating:context + Data(("access" + agent).utf8)))
    }

    func keep(_ rights: AgentRights.Kept, _ agent: String) throws {
        let box = try AES.GCM.seal(JSONEncoder().encode(rights),using:key,authenticating:context + Data(("access" + agent).utf8))
        guard let data = box.combined else { throw VaultError.missingBox }
        var file = rightsFile(agent)
        try data.write(to:file,options:[.atomic,.completeFileProtection])
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try? file.setResourceValues(values)
    }
}

extension Friends {
    /// Whether the Assistant can be asked about this chat: one of those in `AssistantSession.chats`.
    func assistantKnows(_ id: String) -> Bool {
        guard ready, supportsFolders, !ChannelChat.isRef(id), id != "you", !id.hasPrefix("request:") else { return false }
        if LinkedChat.isRef(id) { return shows(id) && !leftAlone(id) }
        guard let row = (groupRows + list.rows("rows")).first(where:{ $0.text("conversation_id") == id }), !row.flag("blocked"), !carrierIDs.contains(id) else { return false }
        return GroupChat.rawID(id) == nil || ["active","invited"].contains(row.text("group_state"))
    }
}

extension AssistantSession {
    /// Every chat the Assistant can act on: with friends, groups, and those of linked apps, also the older ones that the
    /// list leaves out. Feedback channels stay outside it.
    @MainActor func chats(_ core: Friends) -> [ChatChoice] {
        let hidden = core.carrierIDs
        let own = core.choices.filter {
            !hidden.contains($0.id) && ($0.isGroup ? ["active","invited"].contains($0.row.text("group_state")) : !LinkedChat.outside($0.id))
        }
        let linked = core.linkedChoices.filter { !core.leftAlone($0.id,row:$0.row) }
        let known = Set(linked.map(\.id))
        return own + linked + older.filter { !known.contains($0.id) && core.shows($0.id) && !core.leftAlone($0.id,row:$0.row) }
    }

    /// The older chats of linked apps are on this phone already: nothing is fetched for them, and none of their messages is loaded.
    @MainActor func loadOlder(_ core: Friends) async {
        guard core.moreChats else { older = []; olderAt = nil; return }
        guard olderAt != core.pluginsRevision || olderAt == nil else { return }
        let now = core.pluginsRevision
        var found = [JSON]()
        do {
            for app in core.linkedApps where !app.leftAlone {
                var read = 0
                while read < 5000 {
                    let page = try await core.ask("plugin_threads",["app_id":app.id,"offset":read,"assistant":true])
                    let rows = page.rows("threads")
                    read += rows.count
                    for row in rows where LinkedChat.isRef(row.text("ref")) {
                        let unread = row["unread"] as? Int ?? 0
                        found.append(["conversation_id":row.text("ref"),"title":row.text("title"),"subtitle":row.text("text"),
                                      "avatar":row.object("avatar"),"timestamp_ms":row["timestamp_ms"] ?? 0,"unread_count":unread,"unread":unread > 0,
                                      "group":row.flag("group"),"can_send":row.flag("can_reply"),
                                      "app":["id":app.id,"name":app.name,"icon":app.icon] as JSON])
                    }
                    if !page.flag("more") || rows.isEmpty { break }
                }
            }
        } catch { return } // Those in the list are there.
        older = ChatChoice.available(found)
        olderAt = now
    }

    /// Saves what the agent may read from now on. A new choice of all chats or of a folder is `wider`: it includes linked apps.
    /// What went wrong, or nil.
    @MainActor func allow(_ agent: AssistantProfile, _ next: AssistantContext, wider: Bool, core: Friends) async -> String? {
        var rights = AgentRights(core,agent.id)
        let linked = next.selected.filter(LinkedChat.isRef)
        // What is taken away is gone even if the rest can't be saved.
        guard rights.change({ $0.chats.formIntersection(linked) }) else { return "Couldn’t save this. Try again." }
        var own = next
        own.selected.subtract(linked)
        own.folders = false
        if !own.coversChats { own = AssistantContext() }
        let problem = await withCheckedContinuation { done in
            save(agent,name:agent.name,model:agent.model,grant:own,core:core) { done.resume(returning:$0) }
        }
        if let problem { return problem }
        return rights.change {
            $0.chats = linked
            if wider { $0.linked = .yes }
            $0.reads = true
        } ? nil : "Couldn’t save this. Try again."
    }
}
