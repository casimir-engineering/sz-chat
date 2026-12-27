import CryptoKit
import SwiftUI

final class AssistantSession: ObservableObject {
    static let defaultModel = "openai/gpt-4.1-mini"
    /// The same key for the assistant, translations and pictures.
    var key: String { Translation.shared.key }
    @Published private(set) var agents: [AssistantProfile] = []
    @Published private(set) var active: AssistantProfile?
    @Published private(set) var epoch = UUID()
    @Published var saving = false
    var model: String { active?.model ?? Self.defaultModel }
    @Published var turns: [AssistantTurn] = []
    /// What was done in this conversation, and what the person is asked now.
    @Published private(set) var lines: [DoneLine] = []
    @Published private(set) var pause: Pause?
    /// What is being written.
    @Published var draft = ""
    /// The pictures that go with it.
    @Published var pictures = [PastedPicture]()
    /// The files that go with it.
    @Published var files = [Attachment]()
    /// What is being read for it. Another conversation has none of these.
    @Published var reading = Set<UUID>()
    /// The files of what was sent, by turn, until the app closes.
    @Published private(set) var held = [UUID: [Attachment]]()
    /// The turns whose pictures don't go along any more.
    @Published private(set) var away = Set<UUID>()
    /// The pictures of what was sent, by turn, until the app closes.
    @Published private(set) var sent = [UUID: [SentPicture]]()
    /// Those of the message that is worked on. They go back into the field with it.
    private var asked = [PastedPicture]()
    private var askedFiles = [Attachment]()
    /// What can be read for the next message only, and then for the one that is worked on. Never saved.
    @Published var once = AssistantContext()
    @Published var using = AssistantContext()
    /// `using` is all chats but those of linked apps.
    @Published var apart = false
    /// What was being written to an agent when its conversation closed.
    private var unsent = [String: (text: String, pictures: [PastedPicture], files: [Attachment])]()
    /// The agent whose conversation was read from this device.
    private var restored: String?
    /// The agent was taken without knowing which one was used last.
    private var guessed = false
    @Published private(set) var busy = false
    @Published var problem: String?
    /// The key is what stands in the way.
    @Published private(set) var refusedKey = false
    /// The page the agent chose to show. Only while its conversation is on screen.
    @Published var page: AgentPage?
    var shown = false
    /// Older chats of linked apps, which the list leaves out.
    @Published var older: [ChatChoice] = []
    var olderAt: Int?
    private var refs = ChatRefs()
    private var revision = UUID()
    private var work: Task<Void, Never>?
    private var task: AgentTask?

    private func halt() {
        revision = UUID()
        work?.cancel()
        work = nil
        task = nil
        busy = false
        pause = nil
        problem = nil
        refusedKey = false
        using = AssistantContext()
        apart = false
    }

    /// Stops what is under way. A question that nothing was done for yet goes back into the field.
    @MainActor func stop() {
        guard busy else { return }
        let acting = task?.acting == true
        halt()
        problem = "Stopped."
        if acting { drop() } else { takeBack() }
    }

    func settled() { if !busy { problem = nil; refusedKey = false } }

    @discardableResult private func takeBack() -> Bool {
        guard draft.isEmpty, pictures.isEmpty, files.isEmpty, reading.isEmpty, let last = turns.last, last.outgoing, !lines.contains(where:{ $0.after == last.id }) else { drop(); return false }
        turns.removeLast()
        sent[last.id] = nil
        held[last.id] = nil
        draft = last.text
        pictures = asked
        files = askedFiles
        asked = []
        askedFiles = []
        store()
        return true
    }

    /// The app's own copies of what was sent.
    private func drop() {
        asked.forEach { $0.remove() }
        asked = []
        askedFiles = []
    }

    private func close() {
        halt()
        drop()
        if let agent = active?.id, !draft.isEmpty || !pictures.isEmpty || !files.isEmpty { unsent[agent] = (draft,pictures,files) }
        once = AssistantContext()
        epoch = UUID()
        turns.removeAll()
        lines.removeAll()
        refs = ChatRefs()
        draft = ""
        pictures = []
        files = []
        reading = []
        page = nil
        restored = nil
    }

    /// The agent forgets what was said here.
    func clear(core: Friends) {
        guard let agent = active?.id, let vault = core.vault else { problem = "Couldn’t clear this chat. Try again."; return }
        draft = ""
        pictures.forEach { $0.remove() }
        pictures = []
        files = []
        turns.forEach { sent[$0.id] = nil; held[$0.id] = nil; away.remove($0.id) }
        close()
        try? FileManager.default.removeItem(at:vault.conversation(agent))
        restored = agent
    }

    /// Goes on where the conversation with this agent ended.
    func restore(core: Friends) {
        guard let agent = active?.id, restored != agent, let vault = core.vault else { return }
        restored = agent
        let waiting = unsent.removeValue(forKey:agent)
        if draft.isEmpty { draft = waiting?.text ?? "" }
        if pictures.isEmpty { pictures = waiting?.pictures ?? [] }
        if files.isEmpty { files = waiting?.files ?? [] }
        // What waited when the app ended is gone like the words with it.
        if pictures.isEmpty && asked.isEmpty { PastedPicture.forget(AssistantPictures.place(agent),account:core.folderAccount) }
        guard let saved = try? vault.talk(agent) else { return }
        turns = saved.turns + turns
        refs = saved.refs
    }

    private func add(_ turn: AssistantTurn) {
        restore(core:Friends.shared)
        turns.append(turn)
        store()
    }

    private func store() {
        guard let agent = active?.id, restored == agent, let vault = Friends.shared.vault else { return }
        if turns.count > 200 { turns.removeFirst(turns.count - 200) }
        try? vault.keep(LocalVault.Talk(turns:turns,refs:refs),agent)
    }

    @MainActor func undo(_ line: DoneLine) {
        let token = epoch
        Task {
            await line.undo()
            guard line.state == .undone, token == epoch, let last = turns.lastIndex(where:{ !$0.outgoing }) else { return }
            // So that the model knows it with the next request.
            turns[last].more = [turns[last].more ?? "","(The person undid what \(line.tool) had changed.)"].filter { !$0.isEmpty }.joined(separator:"\n")
            store()
        }
    }

    /// Works on what the person asks for until it is done. It goes on while they look at something else in the app.
    @MainActor func ask(_ prompt: String, core: Friends) {
        guard !busy, !saving, reading.isEmpty, let agent = active, let whole = ToolBox.shared else { return }
        halt()
        restore(core:core)
        let token = revision
        remember(agent,core)
        let closed = core.leftAlone(of:refs.linked)
        if !closed.isEmpty {
            refs.forget(closed)
            turns = turns.map { turn in var turn = turn; if !turn.outgoing { turn.kept = true }; return turn }
        }
        let rights = AgentRights(core,agent.id)
        let box = whole.without(rights.off), given = rights.can(.read) ? once : AssistantContext()
        let shots = pictures, chosen = files, papers = Attachment.fitting(files)
        let attached = chats(core).map(\.id).filter { given.includes($0,core.folderBook?.folders ?? []) }
        let turn = AssistantTurn(outgoing:true,text:prompt,more:attached.isEmpty ? nil : given.all ? "(For this request only, the person lets you read all chats.)" : "(Attached chats: " + attached.prefix(200).map(refs.chat).joined(separator:", ") + ")",pictures:shots.isEmpty ? nil : shots.count,files:papers.isEmpty ? nil : papers.map(\.saved))
        // What stands in a picture or a file can be private, and it was written by anyone.
        if !shots.isEmpty || !papers.isEmpty { refs.personal = true; refs.foreign = true }
        if !shots.isEmpty { sent[turn.id] = shots.map { SentPicture(small:$0.small) } }
        if !papers.isEmpty { held[turn.id] = papers }
        add(turn)
        busy = true
        draft = ""
        pictures = []
        files = []
        asked = shots
        askedFiles = chosen
        once = AssistantContext()
        using = given
        let place = turns.last?.id
        let refs = refs
        work = Task {
            // Without it the system may stop the app between two steps as soon as another one is opened.
            let time = UIApplication.shared.beginBackgroundTask(withName:"Assistant")
            defer { UIApplication.shared.endBackgroundTask(time) }
            do {
                if let place, !shots.isEmpty {
                    if await RouterModels.shared.sees(agent.model) == false { throw ModelFailure(text:AssistantPictures.blind) }
                    guard let bytes = await AssistantPictures.ready(shots.map(\.url)) else {
                        throw ModelFailure(text:shots.count == 1 ? "Couldn’t read this picture. Remove it and try another one." : "Couldn’t read one of these pictures. Remove it and try another one.")
                    }
                    guard revision == token else { return }
                    look(place,bytes)
                }
                await loadOlder(core)
                // A folder counts with the chats that are in it now. What comes into it later doesn't become readable.
                var fixed = given
                if !given.all {
                    fixed.selected = Set(chats(core).map(\.id).filter { given.includes($0,core.folderBook?.folders ?? []) })
                    fixed.folderIDs = []
                }
                let hands = AgentHands(core,self,box,refs,words:prompt,once:fixed,rights:rights)
                let conversation = epoch
                let task = AgentTask(box,hands,refs,pause:{ [weak self] next in
                    if self?.revision == token { self?.pause = next }
                }) { [weak self] tool,done in
                    // Also after a tap on Stop: what was agreed to is finished.
                    if let self, self.epoch == conversation { lines.append(DoneLine(done.line ?? "",after:place,tool:tool,photo:done.photo,back:done.undo)) }
                }
                guard revision == token else { return }
                self.task = task
                let going = await history(agent.model,rights)
                guard revision == token else { return }
                let answer = try await Friends.$forAssistant.withValue(true) { try await task.run(agent.model,going.messages) { body in
                    var body = body
                    // Only a model that reads PDFs itself gets one. OpenRouter would otherwise give it to other companies, one of which costs extra.
                    if !going.pdfs.isEmpty { body["plugins"] = [["id":"file-parser","pdf":["engine":"native"]] as JSON] }
                    let key = self.key
                    // The pictures hold no words to look through.
                    let plain = body.merging(["messages":AssistantPictures.words(body.rows("messages"))]) { _,new in new }
                    guard let sent = try? JSONSerialization.data(withJSONObject:plain), let text = String(data:sent,encoding:.utf8) else { throw ModelFailure.improper }
                    if text.contains("sk-or-v1-") || !key.isEmpty && text.contains(key) {
                        throw ModelFailure(text:"A chat, folder, file or page that would go along contains an OpenRouter key. Remove the key there, or clear this chat.")
                    }
                    do { return try await AssistantNetwork.step(body,key:key) }
                    catch let failure as AssistantNetwork.Failure {
                        switch failure {
                        case .malformed, .tooLarge:
                            guard !going.pdfs.isEmpty else { throw failure }
                            // The next try goes without them, unless the person chooses another model.
                            going.pdfs.forEach { $0.refused = agent.model }
                            throw ModelFailure(text:"OpenRouter refused the message with your PDF. If you send it again, only the name of the PDF goes along. Another model may take it.")
                        default: throw failure
                        }
                    }
                } }
                guard revision == token else { return }
                drop()
                forget(going.left)
                refs.lasting = hands.told
                add(AssistantTurn(outgoing:false,text:refs.shown(answer,hands.title),told:answer,apart:rights.can(.read) ? nil : true))
                halt()
                if shown {
                    // It lies over the conversation.
                    if let words = task.page.flatMap({ $0.name == "feedback" ? $0.words : nil }) { Feedback.shared.take(words) } else { page = task.page }
                }
            } catch {
                guard revision == token else { return }
                let why = ModelFailure.of(error)
                halt()
                problem = why.text
                refusedKey = why.key
                // Nothing was answered, so what it may read for this message counts for the next try.
                if takeBack(), !once.coversChats { once = given }
            }
        }
    }

    /// The files of a message, of which only the names are left after a restart.
    func attached(_ turn: AssistantTurn) -> [Attachment] { held[turn.id] ?? (turn.files ?? []).map(Attachment.init) }

    /// As much of the conversation as the model takes in.
    @MainActor private func history(_ model: String, _ rights: AgentRights) async -> Going {
        // Older answers can hold what the agent may not read any more.
        let all = turns.filter { $0.kept != true && (rights.can(.read) || $0.outgoing || $0.apart == true) }.map {
            GoingTurn(turn:$0,pictures:(sent[$0.id] ?? []).compactMap(\.bytes),files:attached($0),away:away.contains($0.id))
        }
        if all.contains(where:{ !$0.pictures.isEmpty || !$0.files.isEmpty }) { return await all.sent(RouterModels.shared.takes(model)) }
        let small = 72_000
        var most = small
        if FileLimits.tools + all.reduce(0, { $0 + $1.size }) > small {
            await RouterModels.shared.load()
            // A token is three bytes or more. Without knowing the model, stay below what nearly all can take in.
            if let context = RouterModels.known(model)?.context { most = min((context - 12_000) * 3,400_000) }
        }
        let found = all.newest(max(most - FileLimits.tools,20_000))
        return Going(messages:(found.isEmpty ? all.suffix(1) : found).map { $0.turn.message([]) })
    }

    /// The pictures as the model gets them.
    private func look(_ turn: UUID, _ bytes: [Data]) {
        for (place,one) in bytes.enumerated() where sent[turn]?.indices.contains(place) == true { sent[turn]?[place].bytes = one }
    }

    /// What there was no room for stays on the screen only, and that stands at it.
    private func forget(_ left: [GoingTurn]) {
        for one in left {
            if one.away { away.insert(one.turn.id); sent[one.turn.id] = sent[one.turn.id]?.map { SentPicture(small:$0.small) } }
            if !one.files.isEmpty { held[one.turn.id] = one.files }
        }
    }

    /// A picture that was pasted. Nil: it can't be opened.
    @MainActor func paste(_ media: PendingMedia?, core: Friends) {
        guard let agent = active else { return }
        guard pictures.count + files.count < FileLimits.most else { problem = "A message can have up to \(FileLimits.most) files. Send these first."; return }
        guard pictures.count < AssistantPictures.most else { problem = "Add up to \(AssistantPictures.most) pictures to one message."; return }
        guard let picture = media.flatMap({ PastedPicture.keep($0,for:AssistantPictures.place(agent.id),account:core.folderAccount) }) else {
            problem = "This picture couldn’t be opened. Try another one."
            return
        }
        settled()
        pictures.append(picture)
        Task {
            if await RouterModels.shared.sees(agent.model) == false, active == agent, !pictures.isEmpty, !busy { problem = AssistantPictures.blind }
        }
    }

    func remove(_ picture: PastedPicture) {
        picture.remove()
        pictures.removeAll { $0 == picture }
        settled()
    }
}

extension AssistantSession {
    func disconnect() {
        close()
        sent.removeAll()
        held.removeAll()
        away.removeAll()
        agents.removeAll()
        active = nil
        saving = false
    }

    func select(_ agent: AssistantProfile) {
        guard !saving, agents.contains(agent), agent != active else { return }
        // With another model or other access it is still the same conversation.
        if agent.id != active?.id {
            // What may be read for the next message counts for whichever agent gets it.
            let given = once
            close()
            once = given
        } else if agent.model != active?.model { settled() }
        active = agent
    }

    /// The person chose this one.
    func pick(_ agent: AssistantProfile, core: Friends) {
        guard !saving, agents.contains(agent) else { return }
        select(agent)
        remember(agent,core)
    }

    private func remember(_ agent: AssistantProfile, _ core: Friends) {
        guessed = false
        try? core.vault?.keep(last:agent.id)
    }

    /// The one that was picked or written to last. Versions before 69 didn't keep that, but the newest conversation tells it.
    private func usedLast(_ core: Friends) -> AssistantProfile? {
        guard let vault = core.vault else { return nil }
        if let id = try? vault.last(), let agent = agents.first(where:{ $0.id == id }) { return agent }
        func written(_ agent: AssistantProfile) -> Date? {
            (try? FileManager.default.attributesOfItem(atPath:vault.conversation(agent.id).path))?[.modificationDate] as? Date
        }
        return agents.compactMap { agent in written(agent).map { (agent,$0) } }.max { $0.1 < $1.1 }?.0
    }

    /// The conversations can be looked at now, a moment after the agents came.
    func settle(core: Friends) {
        guard guessed, core.vault != nil else { return }
        guessed = false
        guard !busy, !saving, !shown, turns.isEmpty, draft.isEmpty, pictures.isEmpty, files.isEmpty, reading.isEmpty, let last = usedLast(core) else { return }
        select(last)
    }

    private func install(_ rows: [JSON], _ core: Friends) -> Bool {
        let next = rows.compactMap(AssistantProfile.init)
        guard next.count == rows.count, !next.isEmpty, Set(next.map(\.id)).count == next.count else { return false }
        agents = next
        if let now = next.first(where:{ $0.id == active?.id }) { select(now); return true }
        guessed = core.vault == nil
        select(usedLast(core) ?? next[0])
        return true
    }

    func refresh(core: Friends) {
        let account = core.folderAccount
        let existing = epoch
        guard !account.isEmpty, core.ready, !saving else { return }
        core.call("assistant_agents",[:],showResultMessage:false, failure:{ _ in }) { [weak self] result in
            guard let self, core.folderAccount == account, self.epoch == existing, !self.saving else { return }
            _ = self.install(result.rows("agents"),core)
        }
    }

    func save(_ original: AssistantProfile?, name: String, model: String, grant: AssistantContext, core: Friends,
              done: @escaping (String?) -> Void) {
        var fields = original?.reference ?? [:]
        fields["grant"] = grant.grant
        fields["name"] = name.trimmingCharacters(in:.whitespacesAndNewlines)
        fields["model"] = model.trimmingCharacters(in:.whitespacesAndNewlines)
        change("assistant_agent_save", fields:fields,core:core,done:done)
    }

    func delete(_ agent: AssistantProfile, core: Friends, done: @escaping (String?) -> Void) {
        let account = core.folderAccount
        change("assistant_agent_delete",fields:agent.reference,core:core) { [weak self] error in
            if error == nil {
                self?.unsent[agent.id] = nil
                PastedPicture.forget(AssistantPictures.place(agent.id),account:account)
            }
            if error == nil, let vault = core.vault {
                try? FileManager.default.removeItem(at:vault.conversation(agent.id))
                try? FileManager.default.removeItem(at:vault.rightsFile(agent.id))
            }
            done(error)
        }
    }

    private func change(_ operation: String, fields: JSON, core: Friends, done: @escaping (String?) -> Void) {
        let account = core.folderAccount
        guard !saving, !account.isEmpty else { done("Wait for the current change."); return }
        saving = true
        core.call(operation,fields,showResultMessage:false,failure:{ [weak self] error in
            guard let self, core.folderAccount == account else { return }
            self.saving = false
            self.refresh(core:core)
            done(error.text("code") == "conflict" ? "Agent changed. Review access again." : "Check the name, model and chats.")
        }) { [weak self] result in
            guard let self, core.folderAccount == account else { return }
            self.saving = false
            if let profile = AssistantProfile(result.object("agent")) {
                if let index = self.agents.firstIndex(where:{ $0.id == profile.id }) { self.agents[index] = profile }
                else { self.agents.append(profile) }
                self.pick(profile,core:core)
                done(nil)
            } else if self.install(result.rows("agents"),core) {
                done(nil)
            } else {
                self.disconnect()
                self.refresh(core:core)
                done("Reload agents to check access.")
            }
        }
    }
}

extension LocalVault {
    /// What was said with an agent, sealed like the state of the chats.
    func conversation(_ agent: String) -> URL {
        let name = SHA256.hash(data:context + Data(agent.utf8)).map { String(format:"%02x",$0) }.joined()
        return url.deletingLastPathComponent().appendingPathComponent("assistant-" + name)
    }

    /// Which agent was used last, sealed beside the conversations.
    private var lastFile: URL { conversation("").appendingPathExtension("last") }

    func last() throws -> String {
        let box = try AES.GCM.SealedBox(combined:Data(contentsOf:lastFile))
        return String(decoding:try AES.GCM.open(box,using:key,authenticating:context + Data("last".utf8)),as:UTF8.self)
    }

    func keep(last agent: String) throws {
        guard let data = try AES.GCM.seal(Data(agent.utf8),using:key,authenticating:context + Data("last".utf8)).combined else { throw VaultError.missingBox }
        var file = lastFile
        try data.write(to:file,options:[.atomic,.completeFileProtection])
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try? file.setResourceValues(values)
    }

    struct Talk: Codable {
        let turns: [AssistantTurn]
        let refs: ChatRefs
    }

    func talk(_ agent: String) throws -> Talk {
        let box = try AES.GCM.SealedBox(combined:Data(contentsOf:conversation(agent)))
        let data = try AES.GCM.open(box,using:key,authenticating:context + Data(agent.utf8))
        // Until version 46 there were only the turns.
        return try (try? JSONDecoder().decode(Talk.self,from:data)) ?? Talk(turns:JSONDecoder().decode([AssistantTurn].self,from:data),refs:ChatRefs())
    }

    func keep(_ talk: Talk, _ agent: String) throws {
        let box = try AES.GCM.seal(JSONEncoder().encode(talk),using:key,authenticating:context + Data(agent.utf8))
        guard let data = box.combined else { throw VaultError.missingBox }
        var file = conversation(agent)
        try data.write(to:file,options:[.atomic,.completeFileProtection])
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try? file.setResourceValues(values)
    }
}
