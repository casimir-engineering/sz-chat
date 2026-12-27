import Foundation

extension Friends {
    /// The library said no. Its words can hold names, so only the code is kept.
    struct Refusal: Error { let code: String }

    @MainActor func ask(_ op: String, _ fields: JSON = [:]) async throws -> JSON {
        try await withCheckedThrowingContinuation { next in
            var open = true
            func end(_ result: Result<JSON,Error>) {
                guard open else { return }
                open = false
                next.resume(with:result)
            }
            call(op,fields,showResultMessage:false,failure:{ end(.failure(Refusal(code:$0.text("code").nonempty ?? "failed"))) }) { end(.success($0)) }
            DispatchQueue.main.asyncAfter(deadline:.now() + 30) { end(.failure(Refusal(code:"timeout"))) }
        }
    }

    /// The chat whose content a snapshot is.
    static func previewed(_ frame: JSON) -> String? {
        switch frame.text("view") {
        case "details": "details " + frame.object("data").text("conversation_id")
        case "nearby": "nearby"
        case "conversation_preview": frame.object("data").text("conversation_id").nonempty
        case "group_conversation": GroupChat.snapshot(frame.object("data"))?.text("conversation_id")
        default: nil
        }
    }

    /// The newest part of a chat as it is now. This changes nothing in the account, not even what is unread.
    @MainActor func glance(_ chat: String) async throws -> JSON {
        // On screen now, so it is here.
        if selected == chat && self.chat.text("conversation_id") == chat { return self.chat }
        let group = GroupChat.rawID(chat)
        let fields: JSON = group.map { ["view":"group_conversation","params":["group_id":$0]] } ?? ["view":"conversation_preview","params":["conversation_id":chat]]
        return try await glance(fields,as:chat)
    }

    /// Another page of the app as it is now. `key`: what `previewed` makes of its snapshots.
    @MainActor func glance(_ view: String, _ params: JSON, as key: String) async throws -> JSON {
        try await glance(params.isEmpty ? ["view":view] : ["view":view,"params":params],as:key)
    }

    @MainActor private func glance(_ fields: JSON, as chat: String) async throws -> JSON {
        // One at a time, or the snapshots couldn't be told apart.
        guard glances[chat] == nil else { throw Refusal(code:"failed") }
        glances[chat] = []
        return try await subscribed(fields,chat)
    }

    @MainActor private func subscribed(_ fields: JSON, _ chat: String) async throws -> JSON {
        try await withCheckedThrowingContinuation { next in
            var open = true
            func end(_ result: Result<JSON,Error>) {
                guard open else { return }
                open = false
                next.resume(with:result)
            }
            // Also after the time is up, what came is kept until the answer: only that tells which snapshots are for the page
            // that the person opened meanwhile.
            call("subscribe",fields,showResultMessage:false,failure:{ [weak self] error in
                if let self { (glances.removeValue(forKey:chat) ?? []).forEach(receive) }
                end(.failure(Refusal(code:error.text("code").nonempty ?? "failed")))
            }) { [weak self] result in
                guard let self else { return }
                let subscription = result.text("subscription")
                let came = glances.removeValue(forKey:chat) ?? []
                if !subscription.isEmpty {
                    glanced.insert(subscription)
                    call("unsubscribe",["subscription":subscription],showResultMessage:false,failure:{ _ in }) { _ in }
                }
                came.filter { $0.text("subscription") != subscription }.forEach(receive)
                guard let own = came.last(where:{ $0.text("subscription") == subscription }) else { end(.failure(Refusal(code:"failed"))); return }
                let data = own.object("data")
                end(.success(GroupChat.rawID(chat) == nil ? data : GroupChat.snapshot(data) ?? [:]))
            }
            DispatchQueue.main.asyncAfter(deadline:.now() + 15) { end(.failure(Refusal(code:"timeout"))) }
        }
    }
}

/// Does each tool of the table, in the same way as the app's own buttons.
@MainActor final class AgentHands {
    let core: Friends
    private let session: AssistantSession
    private let box: ToolBox
    let refs: ChatRefs
    /// What the person asked for.
    let words: String
    /// What may be read until this task is done.
    private var once: AssistantContext
    /// Names or words out of chats went to the model.
    var revealed = false
    /// The addresses that the last look at the web gave.
    var addresses = [String]()
    /// Pictures generated for this request. Each costs the person something.
    var made = 0
    /// `once` is all chats but those of linked apps.
    private var without = false
    private var rights: AgentRights
    /// Every chat, newest first as in the list.
    private var order = [String]()
    private var chats = [String: JSON]()
    /// Blocked people are in no list of the app. They can be unblocked by name. Only a yes for this request opens theirs.
    private var blocked = Set<String>()

    init(_ core: Friends, _ session: AssistantSession, _ box: ToolBox, _ refs: ChatRefs, words: String, once: AssistantContext, rights: AgentRights) {
        self.core = core
        self.session = session
        self.box = box
        self.refs = refs
        self.words = words
        self.once = once
        self.rights = rights
        refresh()
    }

    func refresh() {
        let shut = core.personRows.filter { $0.flag("blocked") && !$0.text("conversation_id").isEmpty }
        blocked = Set(shut.map { $0.text("conversation_id") })
        let now = session.chats(core) + shut.map { ChatChoice(id:$0.text("conversation_id"),title:$0.text("title"),row:$0) }
        order = now.map(\.id)
        chats = Dictionary(now.map { ($0.id,$0.row) }) { first,_ in first }
    }

    /// A chat of this conversation has been closed to AI since. What was read there must not go out any more, not even in other words.
    var closed: Bool { !core.leftAlone(of:refs.linked).isEmpty }

    private var scope: AssistantContext { session.active?.scope ?? AssistantContext() }
    var folders: [ChatFolder] { core.folderBook?.folders ?? [] }

    func situation() -> String {
        let format = DateFormatter()
        format.locale = Locale(identifier:"en_US_POSIX")
        format.dateFormat = "EEEE, yyyy-MM-dd HH:mm"
        let attached = mayRead ? order.filter { covers(once,$0) } : []
        let language = Locale(identifier:"en").localizedString(forLanguageCode:Locale.preferredLanguages.first ?? "en") ?? "English"
        return "It is \(format.string(from:Date())), time zone \(TimeZone.current.identifier). The phone’s language is \(language)."
            + (attached.isEmpty || once.all ? "" : " The person attached these chats to this request, and you may read them: " + attached.prefix(200).map(refs.chat).joined(separator:", ") + ".")
            + (!mayRead ? "" : apart ? " You may read all chats except those with a tab." : own ? " You may read all chats." : "")
            + " If you don’t find a chat, say that you don’t find it, not that it doesn’t exist."
            + lastingWords() + rights.situation
    }

    /// The lasting access that the model knows of. It is kept with its answer.
    private(set) var told = Lasting()

    /// What may be read until that is changed, as it is now.
    private func lasting() -> Lasting {
        let whole = rights.whole(scope)
        guard mayRead, rights.kept.reads, whole.titles, whole.excerpts else { return Lasting() }
        let tabs = rights.kept.linked == .yes, open = Set(order.filter(always))
        if whole.all { return Lasting(all:true,tabs:tabs,chats:tabs ? [] : open.filter(LinkedChat.isRef)) }
        return Lasting(tabs:tabs,folders:Set(folders.filter { whole.folderIDs.contains($0.id) && !$0.ids.isDisjoint(with:open) }.map(\.id)),chats:open)
    }

    /// The lasting access in words for the model, and what changed in it since its last answer.
    private func lastingWords() -> String {
        let now = lasting()
        told = now
        guard mayRead else { return "" }
        var left = 200
        func names(_ chats: Set<String>) -> String? {
            let some = order.filter(chats.contains).prefix(left)
            left -= some.count
            return some.isEmpty ? nil : some.map(refs.chat).joined(separator:", ")
        }
        let shared = folders.filter { now.folders.contains($0.id) }
        let single = now.chats.subtracting(shared.flatMap(\.ids))
        let count = shared.reduce(single.count) { $0 + $1.ids.intersection(now.chats).count }
        let parts = shared.compactMap { folder in names(folder.ids.intersection(now.chats)).map { "the folder “\(folder.name)” (\($0))" } } + [names(single)].compactMap { $0 }
        // While all chats are open for this request anyway, only those with a tab are worth naming.
        let list = parts.isEmpty || own && !apart ? ""
            : " Until the person takes it back, you may \(now.all ? "also " : "")read: \(parts.joined(separator:"; "))\(count > 200 ? "; and more, which find_chats lists" : "")."
        guard session.turns.contains(where:{ !$0.outgoing }) else { return list }
        guard let before = refs.lasting else { return now.nothing ? list : list + " This is what counts now, whatever earlier answers said about it." }

        left = 200
        var given = [String](), taken = [String]()
        if now.all && !before.all { given.append(hasLinked && !now.tabs ? "all chats except those with a tab" : "all chats") }
        if hasLinked && now.all && before.all && now.tabs && !before.tabs { given.append("the chats with a tab") }
        let new = before.all ? [] : shared.filter { !before.folders.contains($0.id) }
        given += new.map { "the folder “\($0.name)”" }
        if let more = names(now.chats.filter { !before.covers($0) }.subtracting(new.flatMap(\.ids))) { given.append(more) }
        // What is open for this request alone may still be read.
        if before.all && !now.all && !everything { taken.append("all chats") }
        if hasLinked && now.all && before.all && before.tabs && !now.tabs && (!everything || apart) { taken.append("all chats with a tab") }
        if let less = names(before.chats.filter { !blocked.contains($0) && !now.covers($0) && !reads($0) }) { taken.append(less) }
        let still = " Earlier answers that said otherwise no longer hold."
        return list + (given.isEmpty ? "" : " The person has since allowed you to read \(given.joined(separator:"; ")).\(still)")
            + (taken.isEmpty ? "" : " You may no longer read \(taken.joined(separator:"; ")).\(still)")
    }

    // What may be read

    /// Reading is turned on. What was allowed counts only then.
    private var mayRead: Bool { rights.can(.read) }
    /// Words may go to the search sites without asking.
    var searches: Bool { rights.searches }
    func allowSearches() { rights.change { $0.searches = true } }
    private func covers(_ access: AssistantContext, _ chat: String) -> Bool {
        access.titles && access.excerpts && chats[chat] != nil && !core.leftAlone(chat,row:chats[chat] ?? [:]) && (!blocked.contains(chat) || access.selected.contains(chat)) && access.includes(chat,folders)
    }
    /// Whether the lasting access was given with this chat in mind.
    private func meant(_ chat: String) -> Bool { !LinkedChat.isRef(chat) || rights.kept.linked == .yes || rights.kept.chats.contains(chat) }
    var all: Bool { scope.all }
    var hasLinked: Bool { chats.keys.contains(where:LinkedChat.isRef) }
    private var everything: Bool { once.all && once.titles && once.excerpts }
    /// All chats but those of linked apps.
    private var own: Bool { everything || rights.kept.reads && scope.all && scope.titles && scope.excerpts }

    /// Nil: all chats.
    func reads(_ chat: String?) -> Bool {
        guard mayRead else { return false }
        guard let chat else { return everything || own && (rights.kept.linked != .unasked || !hasLinked) }
        return covers(once,chat) && !(without && LinkedChat.isRef(chat) && !once.selected.contains(chat)) || always(chat)
    }
    /// Also after this task.
    private func always(_ chat: String) -> Bool { rights.kept.reads && !blocked.contains(chat) && meant(chat) && covers(rights.whole(scope),chat) }
    func named(_ chat: String) -> Bool {
        reads(chat) || mayRead && scope.titles && meant(chat) && chats[chat] != nil && !blocked.contains(chat) && scope.includes(chat,folders)
    }

    /// This call needs chats of linked apps that an access from before would cover now, and the person wasn't asked about them yet.
    func unasked(_ tool: String, _ given: Given) throws -> Bool {
        guard mayRead, rights.kept.reads, rights.kept.linked == .unasked else { return false }
        func open(_ chat: String) -> Bool { LinkedChat.isRef(chat) && !reads(chat) && covers(scope,chat) }
        switch tool {
        // Words of the person are looked for everywhere anyway.
        case "find_chats": return try !said(given["words"] as? String) && matching(given).contains(where:open)
        case "read_last": return try list(given,"chats").contains(where:open)
        case "read_chat": return try open(chat(given))
        case "search_messages","ask_access":
            guard let one = given["chat"] as? String else { return chats.keys.contains(where:open) }
            return try open(refs.id(one))
        default: return false
        }
    }
    /// All chats may be read but those of linked apps.
    var apart: Bool { hasLinked && rights.kept.linked != .yes && (everything ? without : own) }
    func include(_ linked: Bool) {
        rights.change { $0.linked = linked ? .yes : .no }
        told = lasting()
    }

    /// Nil: all chats. `lasting`: also after this task. `linked`: all chats also means those of linked apps.
    /// A yes for a blocked person counts for this request alone.
    func isBlocked(_ chat: String?) -> Bool { chat.map(blocked.contains) ?? false }

    func allow(_ chat: String?, lasting: Bool, linked: Bool = true) async {
        if !lasting || isBlocked(chat) {
            if let chat { once.selected.insert(chat); session.using.selected.insert(chat) }
            else { once.all = true; session.using.all = true; without = !linked; session.apart = without }
            once.titles = true
            once.excerpts = true
            return
        }
        guard let agent = session.active else { return }
        var next = AssistantContext(all:chat == nil,titles:true,excerpts:true)
        if let chat {
            // An earlier choice covered names only, or the start of the newest message. It doesn't grow by itself.
            if rights.kept.reads { next = rights.whole(scope) }
            next.selected.insert(chat)
            next.titles = true
            next.excerpts = true
        }
        let problem = await session.allow(agent,next,wider:chat == nil && linked,core:core)
        rights = AgentRights(core,agent.id)
        if problem == nil && chat == nil && !linked { rights.change { $0.linked = .no } }
        // The model learns of this right away.
        told = self.lasting()
    }

    /// Chats that the agent could read for good once they are in the folder, and can't now.
    private func opened(_ folder: ChatFolder, _ add: [String]) -> [String] {
        guard rights.kept.reads, !all, scope.folderIDs.contains(folder.id), scope.excerpts else { return [] }
        return add.filter { !blocked.contains($0) && !always($0) && (!LinkedChat.isRef($0) || rights.kept.linked == .yes) }
    }

    /// The chats that a call can only be done with access to. Nil: all.
    func needs(_ tool: String, _ given: Given) throws -> [String?] {
        switch tool {
        case "read_chat": return try [chat(given)]
        case "read_last":
            // Those the person left out are left out here too. Only a single one is asked for.
            let asked = try list(given,"chats")
            let missing = asked.filter { !reads($0) && (asked.count == 1 || !blocked.contains($0)) && (asked.count == 1 || !LinkedChat.isRef($0) || rights.kept.linked != .no) }
            return missing.count > 1 ? [nil] : missing
        case "search_messages":
            if given["chat"] != nil { return try [chat(given)] }
            return chats.keys.contains(where:reads) ? [] : [nil]
        // It shows names of people who aren't in any chat.
        case "friend_requests": return own ? [] : [nil]
        default: return []
        }
    }

    // Looking things up

    func title(_ chat: String) -> String { chats[chat]?.text("title").nonempty ?? "Unnamed chat" }
    func quoted(_ chat: String) -> String { "“\(title(chat))”" }
    private func several(_ chats: [String]) -> String { chats.count == 1 ? quoted(chats[0]) : "\(chats.count) chats" }
    /// For the person only, never the agent: tells one of several chats with the same name from the others.
    func whichOne(_ chat: String) -> String {
        let name = title(chat), same = order.filter { chats[$0]?.text("title") == name && tab($0) == tab(chat) }.count
        guard same > 1 else { return "" }
        if blocked.contains(chat) { return "\n\nYou have \(same) chats named “\(name)”. This one is with somebody you blocked." }
        return "\n\nYou have \(same) chats named “\(name)”. The newest message in this one: " + (chats[chat]?.text("subtitle").nonempty.map { short(MessageWords.preview($0),80) } ?? "none")
    }
    /// The name of the tab of a linked app’s chat.
    func tab(_ chat: String) -> String? { chats[chat]?.object("app").text("name").nonempty }
    func row(_ chat: String) throws -> JSON {
        guard let row = chats[chat], !core.leftAlone(chat,row:row) else { throw ToolFailure(ChatRefs.away) }
        return row
    }
    func chat(_ given: Given) throws -> String {
        let id = try refs.id(given["chat"] as? String ?? "")
        _ = try row(id)
        return id
    }
    private func list(_ given: Given, _ name: String) throws -> [String] { try held(given[name] as? [String] ?? []) }
    func held(_ names: [String]) throws -> [String] {
        var seen = Set<String>()
        return try names.map { name in
            let id = try refs.id(name)
            _ = try row(id)
            return id
        }.filter { seen.insert($0).inserted }
    }
    private func isGroup(_ chat: String) -> Bool { GroupChat.rawID(chat) != nil }
    /// Also groups of linked apps, which are chats like any other everywhere else.
    func together(_ chat: String) -> Bool { isGroup(chat) || LinkedChat.isRef(chat) && chats[chat]?.flag("group") == true }

    /// The folder the person means, also where they wrote its name a little differently.
    func folder(_ name: String) throws -> ChatFolder {
        func letters(_ text: String) -> String { String(PickMatch.fold(text).filter { $0.isLetter || $0.isNumber }) }
        var wanted = PickMatch.fold(name.trimmingCharacters(in:CharacterSet(charactersIn:" “”\"")))
        if wanted.hasPrefix("the ") { wanted = String(wanted.dropFirst(4)) }
        if wanted.hasSuffix(" folder") { wanted = String(wanted.dropLast(7)) }
        let core = letters(wanted)
        let ways: [(ChatFolder) -> Bool] = [
            { $0.name == name }, { !core.isEmpty && letters($0.name) == core }, { !wanted.isEmpty && PickMatch.matches(wanted,$0.name) },
            { letters($0.name).count > 2 && core.contains(letters($0.name)) }, { Self.nearly(letters($0.name),core) },
        ]
        let hits = ways.lazy.map { self.folders.filter($0) }.first { !$0.isEmpty } ?? []
        if hits.count == 1 { return hits[0] }
        if hits.count > 1 { throw ToolFailure("Several folders fit: \(hits.map(\.name).joined(separator:", ")). Ask the person which one they mean, unless their words say it.") }
        if folders.isEmpty { throw ToolFailure("There are no folders yet. folder_create makes one.") }
        throw ToolFailure("There is no folder \(name). There are: \(folders.map(\.name).joined(separator:", ")). If one of them is clearly meant, use it, else ask the person.")
    }

    /// One letter in five may be wrong, missing or too many.
    private static func nearly(_ a: String, _ b: String) -> Bool {
        let a = Array(a), b = Array(b), most = min(a.count,b.count) / 5
        guard most > 0, abs(a.count - b.count) <= most else { return false }
        var row = Array(0...b.count)
        for i in a.indices {
            var next = [i + 1]
            for k in b.indices { next.append(min(next[k] + 1,row[k + 1] + 1,row[k] + (a[i] == b[k] ? 0 : 1))) }
            row = next
        }
        return row.last! <= most
    }

    /// Changes the folders, once more if another device was quicker.
    @discardableResult private func change(new: Set<String> = [], _ actions: (FolderBook) throws -> [JSON]) async throws -> FolderBook {
        for _ in 0..<2 {
            while core.editingFolders { try? await Task.sleep(for:.milliseconds(50)) }
            guard let before = core.folderBook else { throw ToolFailure("Folders aren’t available right now.") }
            let work = try actions(before)
            let problem = await withCheckedContinuation { done in core.updateFolders(before,actions:work,new:new) { done.resume(returning:$0) } }
            guard let problem else { return core.folderBook ?? before }
            if let now = FolderBook(try await core.ask("chat_folders"),nested:core.nestsFolders), now.revision >= core.folderBook?.revision ?? 0 { core.folderBook = now }
            if core.folderBook?.revision == before.revision { throw ToolFailure(problem) }
        }
        throw ToolFailure("The folders couldn’t be changed.")
    }

    private func items(_ chat: String) async throws -> [JSON] { try await core.glance(chat).rows("items") }

    func short(_ text: String, _ most: Int = 60) -> String { text.line.count <= most ? text.line : text.line.prefix(most) + "…" }

    // The tools

    func prepare(_ tool: String, _ given: Given) async throws -> Prepared {
        func text(_ name: String) -> String { given[name] as? String ?? "" }
        func look(_ read: @escaping () async throws -> JSON) -> Prepared { Prepared { Outcome(told:try await read()) } }
        switch tool {
        case "find_chats": return look { try self.find(given) }
        case "read_chat":
            let chat = try chat(given)
            return look { try await self.messages(chat,given["count"] as? Int ?? 20) }
        case "read_last":
            let asked = try list(given,"chats")
            return look { try await self.last(asked,given["count"] as? Int ?? 3) }
        case "search_messages": return look { try await self.search(given) }
        case "list_folders": return look { self.folderList() }
        case "web_search","web_page","folder_picture","group_picture","my_picture": return try await prepareWeb(tool,given)
        case "list_settings": return look { self.settings() }
        case "check_update": return look { await self.newest() }
        case "write_feedback": return try feedback(text("text"))
        case "change_setting": return Prepared { try await self.setting(text("name"),text("value")) }
        case "folder_plan": return try plan(given)
        case "folder_create":
            let chats = try list(given,"chats"), into = try (given["in"] as? String).map(folder)
            return Prepared { try await self.create(text("name"),chats,into) }
        case "folder_rename":
            let folder = try folder(text("folder"))
            return Prepared { try await self.rename(folder,text("name")) }
        case "folder_mute": return try muteFolder(folder(text("folder")),given["muted"] as? Bool == true,hours:given["hours"] as? Int)
        case "folder_chats":
            let folder = try folder(text("folder")), add = try list(given,"add"), remove = try list(given,"remove")
            let more = opened(folder,add.filter { !folder.ids.contains($0) })
            return Prepared(title:more.isEmpty ? "" : "Put \(several(more)) into “\(folder.name)”?",
                            detail:mayRead ? "I may read the chats in this folder, so I could read \(more.count == 1 ? "it" : "them") too."
                                : "If you let me read chats again, I could read \(more.count == 1 ? "it" : "them") too.",button:"Put in") {
                try await self.fill(folder,add,remove)
            }
        case "folder_move":
            let folder = try folder(text("folder")), into = try (given["in"] as? String).map(self.folder)
            return Prepared { try await self.move(folder,into,top:given["top"] as? Bool == true,place:(given["place"] as? Int).map { $0 - 1 }) }
        case "folder_delete":
            let folder = try folder(text("folder"))
            return Prepared {
                try await self.change { _ in [["op":"delete","folder_id":folder.id]] }
                return Outcome(line:"Deleted the folder “\(folder.name)”. What was in it is still here.",undo:{ try await self.change { _ in [["op":"restore","folder_id":folder.id]] } })
            }
        case "chat_change":
            let chats = try list(given,"chats")
            guard (1...500).contains(chats.count) else { throw ToolFailure("Give 1 to 500 chats.") }
            guard given["read"] as? Bool == true else {
                if given["read"] != nil { throw ToolFailure("Chats can’t be marked as unread here.") }
                return Prepared { try await self.change(chats,given) }
            }
            guard given.count == 2 else { throw ToolFailure("Marking as read can’t be undone, the rest can. Do them in two calls.") }
            let new = chats.filter { (self.chats[$0]?["unread_count"] as? Int ?? 0) > 0 }
            if new.isEmpty { return Prepared { Outcome(told:["done":true,"note":"Nothing had to change."]) } }
            return Prepared(title:"Mark \(several(new)) as read?",detail:"People there may see that you’ve read their messages.",button:"Mark as read") { try await self.markRead(new) }
        case "write_draft":
            let chat = try chat(given)
            return Prepared { try self.draft(chat,text("text")) }
        case "open":
            let page = text("page"), chat = try given["chat"] == nil ? nil : chat(given)
            if page == "chat" && chat == nil { throw ToolFailure("Give the chat.") }
            return Prepared { Outcome(told:["opens_after_your_answer":true],page:AgentPage(name:page,chat:chat,words:text("words"))) }
        case "call":
            let chat = try chat(given)
            guard core.supportsCalls, !isGroup(chat), ChatState.canForward(try row(chat),from:"") else { throw ToolFailure("This chat can’t be called from here. Offer to open it.") }
            return Prepared { Outcome(told:["opens_after_your_answer":true,"note":"The person starts the call with one tap on the phone."],page:AgentPage(name:"chat",chat:chat)) }
        case let name where name.hasPrefix("message_") || name == "write_message": return try await prepareMessage(tool,given)
        default: return try await preparePeople(tool,given)
        }
    }

    /// What the person wrote may be looked for everywhere: it is no secret from the model.
    private func said(_ query: String?) -> Bool {
        guard let query = query.map({ PickMatch.fold($0).trimmingCharacters(in:.whitespaces) }) else { return false }
        return query.count > 1 && OwnWords.stand(query,in:PickMatch.fold(words))
    }

    /// The chats that a call of find_chats is about, whatever their names.
    private func matching(_ given: Given) throws -> [String] {
        let folder = try (given["folder"] as? String).map(self.folder)
        let local = core.local
        let found = order.filter { id in
            let row = chats[id] ?? [:]
            let fits = switch given["only"] as? String {
            case "unread": ChatSort.unread(row)
            case "pinned": local.pinned.contains(id)
            case "archived": local.archived.contains(id)
            case "muted": row.flag("muted")
            case "groups": together(id)
            case "friends": !isGroup(id) && !LinkedChat.isRef(id)
            case "no folder": !folders.contains { $0.ids.contains(id) }
            default: true
            }
            return fits && folder?.ids.contains(id) != false
        }
        let times = Dictionary(uniqueKeysWithValues:found.map { ($0,FolderRow.time(chats[$0] ?? [:])) })
        return found.sorted { times[$0]! > times[$1]! }
    }

    private func find(_ given: Given) throws -> JSON {
        let query = given["words"] as? String, asked = said(query)
        var hidden = 0, unnamed = 0
        let rows = try matching(given).filter { id in
            if blocked.contains(id), !asked, !named(id) { return false }
            guard let query else { return !blocked.contains(id) || named(id) }
            if asked || named(id) { return PickMatch.matches(query,chats[id]?.text("title") ?? "") }
            hidden += 1
            return false
        }
        let from = given["from"] as? Int ?? 0
        let shown = rows.dropFirst(from).prefix(100)
        let day = DateFormatter()
        day.locale = Locale(identifier:"en_US_POSIX")
        day.dateFormat = "yyyy-MM-dd"
        var result: JSON = ["total":rows.count,"chats":shown.map { id -> JSON in
            let row = chats[id] ?? [:]
            var told: JSON = ["chat":refs.chat(id),"type":!together(id) ? LinkedChat.isRef(id) ? "chat" : "friend" : row.text("group_state") == "invited" ? "group invitation" : "group"]
            if named(id) { told["name"] = row.text("title"); revealed = true } else { unnamed += 1 }
            if let tab = row.object("app").text("name").nonempty { told["tab"] = tab }
            if let count = row["unread_count"] as? Int, count > 0 { told["unread"] = count } else if ChatSort.unread(row) { told["unread"] = true }
            if core.local.pinned.contains(id) { told["pinned"] = true }
            if core.local.archived.contains(id) { told["archived"] = true }
            if row.flag("muted") { told["muted"] = true }
            if row.flag("blocked") { told["blocked"] = true }
            let time = FolderRow.time(row)
            if time > 0 { told["last_message"] = day.string(from:Date(timeIntervalSince1970:Double(time) / 1000)) }
            let inside = folders.filter { $0.ids.contains(id) }.map(\.name)
            if !inside.isEmpty { told["folders"] = inside }
            return told
        }]
        if rows.count > from + shown.count { result["more_from"] = from + shown.count }
        if unnamed > 0 { result["note"] = "You may not read the names of \(unnamed) of these. Act on them without names\(mayRead ? ", or use ask_access if the task needs names" : "")." }
        if hidden > 0 { result["not_searched"] = "\(hidden) chats whose names you may not read. Search with the person’s own words\(mayRead ? ", or use ask_access" : "")." }
        return result
    }

    /// `closed`: see there.
    private func sender(_ chat: String, _ item: JSON, _ closed: Set<String>) -> String {
        if item.text("direction") == "out" { return "the person" }
        return closed.contains(item.text("sender_id")) ? "Member" : MessageContent(item).sender.nonempty ?? title(chat)
    }

    /// Who of these people in a group gets no name here: those the person blocked. By ID, as anybody can change their name,
    /// and the library knows them also when they are no longer in the list of chats. Without an answer it's no name either.
    func closed(_ chat: String, _ people: [String]) async -> Set<String> {
        guard GroupChat.rawID(chat) != nil else { return [] }
        // Nobody knows who that is.
        var closed: Set = [""]
        for person in Set(people) where !person.isEmpty && person != "you" {
            let facts = try? await core.ask("person",["conversation_id":chat,"member_id":person])
            if facts?.flag("blocked") != false { closed.insert(person) }
        }
        return closed
    }

    /// Who wrote these messages of a group, by message. What a search finds comes with a name only.
    private func writers(_ chat: String, _ messages: [String]) async -> [String: String] {
        guard let group = GroupChat.rawID(chat) else { return [:] }
        var writers = [String: String]()
        for message in messages where writers[message] == nil {
            let page = try? await core.glance("group_conversation",HistorySearch.groupParams(group:group,message:message),as:chat)
            for item in page?.rows("items") ?? [] { writers[item.text("history_id")] = item.text("direction") == "out" ? "you" : item.text("sender_id") }
        }
        return writers
    }

    private func messages(_ chat: String, _ count: Int) async throws -> JSON {
        var day = ""
        let items = try await items(chat), closed = await closed(chat,items.map { $0.text("sender_id") })
        let rows = items.compactMap { item -> JSON? in
            if item.text("kind") == "day" { day = item.text("label") }
            guard ["message","transfer"].contains(item.text("kind")) else { return nil }
            let message = MessageContent(item)
            var told: JSON = ["message":refs.message(chat,item.text("item_id")),"from":sender(chat,item,closed)]
            if let body = message.body.nonempty { told["text"] = String(self.told(body,item.text("item_id")).prefix(4000)) }
            if let quote = message.quote.nonempty { told["answers"] = short(self.told(quote,item.object("quote").text("item_id")),200) }
            if let name = message.name.nonempty { told["file"] = name }
            if let kind = message.media.nonempty { told["kind"] = kind }
            if let words = VoiceText.words(item) { told["spoken"] = String(words.prefix(4000)) }
            let actions = Self.actions(item).map { $0.text("action") } + (item.rows("actions").contains { $0.text("action") == "edit_message" } ? ["message_edit"] : [])
            if !actions.isEmpty { told["actions"] = actions }
            if let time = [day,item.text("time_label")].filter({ !$0.isEmpty }).joined(separator:", ").nonempty { told["time"] = time }
            return told
        }
        revealed = true
        return ["name":title(chat),"messages_oldest_first":Array(rows.suffix(count))]
    }

    /// A few messages of many chats at once, short.
    private func last(_ asked: [String], _ count: Int) async throws -> JSON {
        let open = asked.filter(reads)
        revealed = true
        var rows = [JSON]()
        for chat in open.prefix(25) {
            let items = try await items(chat).filter { ["message","transfer"].contains($0.text("kind")) }.suffix(count)
            let closed = await closed(chat,items.map { $0.text("sender_id") })
            rows.append(["chat":refs.chat(chat),"name":title(chat),"messages_oldest_first":items.map { item in
                sender(chat,item,closed) + ": " + short(told(MessageContent(item).body.nonempty ?? VoiceText.words(item) ?? MessageContent(item).title,item.text("item_id")),240)
            }])
        }
        var result: JSON = ["chats":rows]
        if open.count > 25 {
            result["not_read"] = open.dropFirst(25).map(refs.chat)
            result["note"] = "Read those of not_read with another call."
        }
        if asked.count > open.count { result["not_allowed"] = asked.filter { !open.contains($0) }.map(refs.chat) }
        return result
    }

    private func search(_ given: Given) async throws -> JSON {
        let chat = try given["chat"] == nil ? nil : chat(given)
        var search = HistorySearch(conversation:chat,query:String(((given["words"] as? String) ?? "").prefix(200)),paged:core.supportsGroupSearch)
        revealed = true
        guard let (token,fields) = search.begin() else { throw ToolFailure("This can’t be searched.") }
        search.finish(token,reply:try await core.ask("search_messages",fields))
        let shut = chats.keys.count { !blocked.contains($0) && !reads($0) }
        let hits = search.results.filter { chats[$0.id.conversation] != nil && reads($0.id.conversation) }
        var named = Set<ChatDestination>()
        for (chat,hits) in Dictionary(grouping:hits,by:\.id.conversation) {
            guard GroupChat.rawID(chat) != nil else { named.formUnion(hits.map(\.id)); continue }
            let writers = await writers(chat,hits.compactMap(\.id.message)), closed = await closed(chat,Array(writers.values))
            for hit in hits { if let writer = writers[hit.id.message ?? ""], !closed.contains(writer) { named.insert(hit.id) } }
        }
        var result: JSON = ["found":hits.map { hit -> JSON in
            let id = hit.id.conversation
            return ["chat":refs.chat(id),"name":title(id),"message":refs.message(id,hit.id.message ?? ""),"from":named.contains(hit.id) ? hit.sender : "Member","time":hit.time,
                    "text":ShownWords.shared.items.contains(hit.id.message ?? "") ? hit.excerpt.map { $0.text("text") }.joined()
                        : MessageWords.excerpt(hit.excerpt.map { ($0.text("text"),false) },as:MessageWords.withheld).map(\.text).joined()]
        }]
        if chat == nil && shut > 0 { result["not_searched"] = "\(shut) chats you may not read. Use ask_access if the task needs them." }
        return result
    }

    private func folderList() -> JSON {
        ["folders":folders.map { folder -> JSON in
            let beside = core.folderBook?.inside(folder.parent) ?? []
            var told: JSON = ["name":folder.name,"place":(beside.firstIndex(of:folder) ?? 0) + 1,"has_picture":!folder.picture.isEmpty,
                              "chats":order.filter { folder.ids.contains($0) && !blocked.contains($0) }.prefix(60).map(refs.chat),"chat_count":folder.ids.subtracting(blocked).count { !core.leftAlone($0) }]
            if let parent = core.folderBook?.folder(folder.parent) { told["in"] = parent.name }
            if folder.quiet { told["muted"] = true }
            return told
        }]
    }

    // Settings

    private func settings() -> JSON {
        let now = AgentSettings(core:core)
        return ["settings":box.settings.compactMap { spec -> JSON? in
            now.value(spec.name).map { ["name":spec.name,"label":spec.label,"value":$0,"can_be":spec.values] }
        }]
    }

    private func setting(_ name: String, _ raw: String) async throws -> Outcome {
        let now = AgentSettings(core:core)
        guard let spec = box.settings.first(where:{ $0.name == name.lowercased().replacingOccurrences(of:" ",with:"_") }), let before = now.value(spec.name) else {
            throw ToolFailure("There is no setting \(name). There are: \(box.settings.map(\.name).filter { now.value($0) != nil }.joined(separator:", ")).")
        }
        let next = try now.checked(spec,raw)
        if next == before { return Outcome(told:["done":true,"note":"It was set to this already."]) }
        try await now.set(spec.name,next)
        return Outcome(line:"\(spec.label): \(now.shown(spec.name,next)), was \(now.shown(spec.name,before))",undo:{ try await now.set(spec.name,before) })
    }

    // Folders

    private func valid(_ name: String) throws -> String {
        guard let title = ChatFolder.title(name) else { throw ToolFailure("A name has 1 to 80 letters.") }
        return title
    }

    private func create(_ name: String, _ chats: [String], _ into: ChatFolder?) async throws -> Outcome {
        let name = try valid(name)
        if core.folderBook?.has(name) == true { throw ToolFailure("There is a folder \(name) already. Every name can be there only once, also in different folders.") }
        let before = Set(folders.map(\.id))
        let now = try await change { _ in FolderBook.edits(nil,name:name,ids:Set(chats),parent:into?.id) }
        let made = now.folders.first { !before.contains($0.id) }?.id
        return Outcome(line:"Created the folder “\(name)”" + (into.map { " in “\($0.name)”" } ?? "") + (chats.isEmpty ? "" : " with " + several(chats)),
                       undo:made.map { id in { try await self.change { _ in [["op":"delete","folder_id":id]] } } })
    }

    private func rename(_ folder: ChatFolder, _ name: String) async throws -> Outcome {
        let name = try valid(name)
        try await change { _ in [["op":"rename","folder_id":folder.id,"name":name]] }
        return Outcome(line:"Renamed “\(folder.name)” to “\(name)”",undo:{ try await self.change { _ in [["op":"rename","folder_id":folder.id,"name":folder.name]] } })
    }

    private func fill(_ folder: ChatFolder, _ add: [String], _ remove: [String]) async throws -> Outcome {
        let more = add.filter { !folder.ids.contains($0) }, less = remove.filter(folder.ids.contains)
        if more.isEmpty && less.isEmpty { return Outcome(told:["done":true,"note":"Nothing had to change."]) }
        func edit(_ more: [String], _ less: [String]) -> [JSON] {
            (more.isEmpty ? [] : [["op":"add","folder_id":folder.id,"chat_ids":more]]) + (less.isEmpty ? [] : [["op":"remove","folder_id":folder.id,"chat_ids":less]])
        }
        try await change { _ in edit(more,less) }
        let line = [more.isEmpty ? "" : "Added \(several(more)) to “\(folder.name)”",less.isEmpty ? "" : "Took \(several(less)) out of “\(folder.name)”"].filter { !$0.isEmpty }.joined(separator:". ")
        return Outcome(line:line,undo:{
            self.refresh()
            // One that is gone meanwhile can't be put back.
            let back = edit(less.filter { self.chats[$0] != nil },more)
            if !back.isEmpty { try await self.change { _ in back } }
        })
    }

    private func move(_ folder: ChatFolder, _ into: ChatFolder?, top: Bool, place: Int?) async throws -> Outcome {
        guard let book = core.folderBook, book.nested else { throw ToolFailure("Folders aren’t available right now.") }
        if into == nil && !top && place == nil { throw ToolFailure("Give in, top or place.") }
        let parent = into?.id ?? (top ? nil : folder.parent)
        if let parent, book.within(folder.id).contains(parent) { throw ToolFailure("A folder can’t go into itself or a folder inside it.") }
        let old = book.inside(folder.parent).firstIndex(of:folder)
        if parent == folder.parent && (place == nil || place == old) { return Outcome(told:["done":true,"note":"It is there already."]) }
        let now = try await change { _ in [FolderBook.place(folder.id,parent,place)] }
        let line = parent == folder.parent ? "Moved “\(folder.name)” to place \((now.inside(parent).firstIndex { $0.id == folder.id } ?? 0) + 1)"
            : into.map { "Moved “\(folder.name)” into “\($0.name)”" } ?? "Moved “\(folder.name)” out of “\(book.folder(folder.parent)?.name ?? "")”"
        return Outcome(line:line,undo:{ try await self.change { _ in [FolderBook.place(folder.id,folder.parent,old,tab:folder.tab)] } })
    }

    /// Many folders and chats at once: one card with all of it, one Undo.
    private func plan(_ given: Given) throws -> Prepared {
        guard let before = core.folderBook else { throw ToolFailure("Folders aren’t available right now.") }
        let asked = try (given["folders"] as? [PlannedFolder] ?? []).map { PlannedFolder(name:$0.name,parent:$0.parent,chats:try held($0.chats)) }
        let plan = try FolderPlan(before,asked,take:given["move"] as? Bool == true,find:folder)
        if plan.empty { throw ToolFailure("Nothing would change: all of this is so already.") }
        let count = plan.chats.count
        let sorted = count == 0 ? "" : count == 1 ? "1 chat" : "\(count) chats"
        let made = plan.made == 0 ? "" : plan.made == 1 ? "1 new folder" : "\(plan.made) new folders"
        var detail = [String]()
        let gone = plan.leave.values.reduce(into:Set<String>()) { $0.formUnion($1) }
        if !gone.isEmpty {
            detail.append((gone.count == 1 ? "1 chat leaves" : "\(gone.count) chats leave") + " the folders they are in now: "
                + before.folders.filter { plan.leave[$0.id] != nil }.map(\.name).joined(separator:", ") + ".")
        }
        var seen = Set<String>()
        let widened = plan.steps.flatMap { step in step.folder.map { opened($0,step.add) } ?? [] }.filter { seen.insert($0).inserted }
        if !widened.isEmpty { detail.append((mayRead ? "I may read some of these folders, so I could then also read: " : "If you let me read chats again, I could then also read: ") + "\(widened.map(title).joined(separator:", ")).") }
        let question = sorted.isEmpty ? "Arrange your folders like this?" : made.isEmpty ? "Sort \(sorted) like this?" : "Sort \(sorted), with \(made)?"
        return Prepared(title:question,detail:detail.joined(separator:"\n"),rows:plan.rows(title)) {
            @MainActor func back() async throws {
                self.refresh()
                func way(_ now: FolderBook) -> [JSON] { plan.back(now) { self.chats[$0] != nil } }
                guard let now = self.core.folderBook, !way(now).isEmpty else { return }
                try await self.change { now in
                    let actions = way(now)
                    if actions.isEmpty { throw ToolFailure("The folders changed.") }
                    return actions
                }
            }
            if self.core.folderBook?.revision != before.revision { throw ToolFailure("The folders changed meanwhile. Look at them again and make a new plan.") }
            do { try await plan.run { actions in try await self.change(new:plan.newFolders) { _ in actions } } }
            catch {
                let whole = (try? await back()) != nil
                throw ToolFailure([(error as? ToolFailure)?.text ?? "",whole ? "Nothing was changed." : "A part of the plan was done and stays. Tell the person, and look at the folders again."]
                    .filter { !$0.isEmpty }.joined(separator:" "))
            }
            let line = sorted.isEmpty ? "Arranged your folders" + (made.isEmpty ? "" : ", with " + made) : "Sorted " + sorted + (made.isEmpty ? "" : " and made " + made)
            return Outcome(line:line,undo:back)
        }
    }

    // Chats

    private func markRead(_ chats: [String]) async throws -> Outcome {
        for chat in chats {
            let row = try row(chat)
            if let group = GroupChat.rawID(chat) {
                _ = try await core.ask("mark_group_read",["group_id":group,"through_history_id":row.text("latest_history_id")])
            } else { _ = try await core.ask("mark_read",["conversation_id":chat]) }
        }
        return Outcome(line:"Marked \(several(chats)) as read")
    }

    /// `follows`: not muted itself, only by its folder. `always`: notifies whatever its folders do.
    private func mute(_ chat: String, _ on: Bool, until: Date? = nil, follows: Bool = false, always: Bool = false) async throws {
        try await withCheckedThrowingContinuation { (next: CheckedContinuation<Void,Error>) in
            if follows { MuteTimes.shared.follow(chat,failure:{ next.resume(throwing:Friends.Refusal(code:"failed")) }) { next.resume() } }
            else if on { MuteTimes.shared.mute(chat,until:until,failure:{ next.resume(throwing:Friends.Refusal(code:"failed")) }) { next.resume() } }
            else { MuteTimes.shared.unmute(chat,always:always,failure:{ next.resume(throwing:Friends.Refusal(code:"failed")) }) { next.resume() } }
        }
    }

    private func change(_ chats: [String], _ given: Given) async throws -> Outcome {
        var lines = [String](), back = [() async throws -> Void](), skipped = [String]()
        let pinned = given["pinned"] as? Bool, archived = given["archived"] as? Bool
        if pinned == true && archived == true { throw ToolFailure("A chat is either pinned or in the archive.") }
        if pinned != nil || archived != nil {
            let before = core.local
            core.edit { state in
                for chat in chats {
                    if let pinned, state.pinned.contains(chat) != pinned { state.togglePin(chat) }
                    if let archived, state.archived.contains(chat) != archived { state.toggleArchive(chat) }
                }
            }
            let after = core.local
            let pins = chats.filter { before.pinned.contains($0) != after.pinned.contains($0) }
            let shelf = chats.filter { before.archived.contains($0) != after.archived.contains($0) }
            if pinned != nil && !pins.isEmpty { lines.append((pinned == true ? "Pinned " : "Unpinned ") + several(pins)) }
            if archived != nil && !shelf.isEmpty { lines.append((archived == true ? "Archived " : "Took out of the archive: ") + several(shelf)) }
            back.append {
                self.core.edit { state in
                    // Only where the person hasn't changed it since.
                    for chat in Set(pins + shelf) where state.pinned.contains(chat) == after.pinned.contains(chat) && state.archived.contains(chat) == after.archived.contains(chat) {
                        state.pinned.remove(chat)
                        state.archived.remove(chat)
                        if before.pinned.contains(chat) { state.pinned.insert(chat) }
                        if before.archived.contains(chat) { state.archived.insert(chat) }
                    }
                }
            }
        }
        let hours = given["muted"] as? Bool == false ? nil : given["mute_hours"] as? Int
        if let muted = hours == nil ? given["muted"] as? Bool : true {
            let until = hours.map { Date().addingTimeInterval(Double($0) * 3600) }
            var changed = [(chat: String, was: Bool, end: Date?, follows: Bool, always: Bool)]()
            for chat in chats {
                let row = try row(chat)
                if isGroup(chat) && !core.mutesGroups { skipped.append("\(refs.chat(chat)) is a group, and groups can’t be muted here yet"); continue }
                // The older chats of linked apps come without it.
                let now = row["muted"] == nil && LinkedChat.isRef(chat) ? try await core.glance(chat) : row, was = now.flag("muted"), end = MuteTimes.end(now)
                if was == muted && (!muted || until == end) { continue }
                do { try await mute(chat,muted,until:until) } catch { skipped.append("\(refs.chat(chat)) couldn’t be changed"); continue }
                changed.append((chat,was,end,core.onlyMuted(with:now) != nil,now.flag("always_notify")))
            }
            if !changed.isEmpty {
                lines.append((muted ? "Muted " : "Notifications on for ") + several(changed.map(\.chat)) + (hours.map { $0 == 1 ? " for 1 hour" : " for \($0) hours" } ?? ""))
                back.append { for one in changed { try await self.mute(one.chat,one.was,until:one.end,follows:one.follows,always:one.always) } }
            }
        }
        var told: JSON = ["done":!lines.isEmpty]
        if !skipped.isEmpty { told["not_possible"] = skipped } else if lines.isEmpty { told["note"] = "Nothing had to change." }
        return lines.isEmpty ? Outcome(told:told) : Outcome(told:told,line:lines.joined(separator:". "),undo:{ for step in back.reversed() { try await step() } })
    }

    func keyless(_ text: String) throws {
        if text.contains("sk-or-v1-") || !session.key.isEmpty && text.contains(session.key) { throw ToolFailure("The message contains a key.") }
    }

    private func draft(_ chat: String, _ text: String) throws -> Outcome {
        if let now = core.local.drafts[chat], !now.body.isEmpty || !now.quote.isEmpty { throw ToolFailure("The person has an unsent text in this chat. It stays as it is.") }
        guard !text.isEmpty else { throw ToolFailure("The message is empty.") }
        guard text.utf8.count <= 4096 else { throw ToolFailure("The message is too long.") }
        try keyless(text)
        let draft = Draft(body:text)
        core.edit { $0.update(draft,in:chat) }
        return Outcome(line:"Draft in \(quoted(chat)): \(short(text))",undo:{
            // Not if the person has gone on writing.
            guard self.core.local.drafts[chat] == draft else { throw ToolFailure("The draft was changed.") }
            self.core.edit { $0.update(Draft(),in:chat) }
        })
    }
}
