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
    /// The agent whose conversation was read from this device.
    private var restored: String?
    @Published var plan: AssistantPlan?
    @Published var busy = false
    @Published var applying = false
    @Published var problem: String?
    /// The key is what stands in the way.
    @Published private(set) var refusedKey = false
    /// A question that wasn’t answered goes back into the field.
    @Published var returned: String?
    private var revision = UUID()
    private var network: Task<Void, Never>?

    func resetPlan() {
        revision = UUID()
        network?.cancel()
        network = nil
        busy = false
        applying = false
        plan = nil
        problem = nil
        refusedKey = false
    }

    /// Stops what is under way, or answers a suggestion with no.
    func dismiss() {
        if busy { takeBack() } else if plan != nil { note("The person declined this suggestion. Nothing changed.") }
        resetPlan()
    }

    private func takeBack() {
        guard let last = turns.last, last.outgoing else { return }
        turns.removeLast()
        returned = last.text
        store()
    }

    private func note(_ text: String) {
        guard let last = turns.indices.last, !turns[last].outgoing else { return }
        turns[last].more = text
        store()
    }

    private func close() {
        resetPlan()
        epoch = UUID()
        turns.removeAll()
        restored = nil
    }

    /// The agent forgets what was said here.
    func clear(core: Friends) {
        guard let agent = active?.id, let vault = core.vault else { problem = "Couldn’t clear this chat. Try again."; return }
        close()
        try? FileManager.default.removeItem(at:vault.conversation(agent))
        restored = agent
    }

    /// Goes on where the conversation with this agent ended.
    func restore(core: Friends) {
        guard let agent = active?.id, restored != agent, let vault = core.vault else { return }
        restored = agent
        turns = ((try? vault.turns(agent)) ?? []) + turns
    }

    private func add(_ turn: AssistantTurn) {
        turns.append(turn)
        let core = Friends.shared
        restore(core:core)
        store()
    }

    private func store() {
        guard let agent = active?.id, restored == agent, let vault = Friends.shared.vault else { return }
        if turns.count > 200 { turns.removeFirst(turns.count - 200) }
        try? vault.keep(turns,agent)
    }

    func send(_ request: AssistantRequest, core: Friends) {
        guard !busy, !saving, active == request.agent, !key.isEmpty, !request.prompt.contains(key), !request.model.contains(key),
              request.current(account:core.folderAccount, book:core.folderBook, choices:core.agentChoices) else {
            problem = "Check your key and chat selection."
            return
        }
        resetPlan()
        let token = revision
        let credential = key
        busy = true
        add(AssistantTurn(outgoing:true,text:request.prompt,more:request.shared.isEmpty ? nil : "Chats shared with this message:\n" + request.shared))
        func fail(_ text: String) {
            guard self.revision == token else { return }
            self.takeBack()
            self.problem = text
            self.busy = false
        }
        func refused(_ error: JSON) {
            if error.text("code") == "conflict" { core.refreshFolders(); self.refresh(core:core) }
            fail("Try fewer chats or turn off previews. Check your model and message length.")
        }
        core.call("assistant_prepare", request.fields, showResultMessage:false, failure:refused) { [weak self] result in
            guard let self, self.revision == token else { return }
            let ticket = result.text("ticket")
            guard !ticket.isEmpty else { fail("Couldn’t verify access. Nothing was sent."); return }
            // The library makes the request. What was said before goes in after its instructions.
            var body = result.object("body")
            var messages = body.rows("messages")
            let size = (try? JSONSerialization.data(withJSONObject:body).count) ?? 0
            // About three bytes to a token, and half of what the model takes stays free.
            let room = min(220_000 - size,(MainActor.assumeIsolated { RouterModels.known(request.model)?.context } ?? 32_000) * 3 / 2)
            messages.insert(contentsOf:AssistantTurn.recent(request.earlier,bytes:room),at:min(1,messages.count))
            body["messages"] = messages
            self.network = Task { @MainActor [weak self] in
                do {
                    try Task.checkCancellation()
                    let content = try await AssistantNetwork.send(body:body, key:credential)
                    try Task.checkCancellation()
                    guard let self, token == self.revision else { return }
                    var fields = request.fields
                    fields["ticket"] = ticket
                    fields["content"] = content
                    core.call("assistant_plan", fields, showResultMessage:false, failure:refused) { [weak self] result in
                        guard let self, token == self.revision else { return }
                        guard let proposal = AssistantPlan(result,request:request,ticket:ticket) else {
                            return fail("That action isn’t available. Nothing changed.")
                        }
                        self.busy = false
                        if !proposal.reply.isEmpty { self.add(AssistantTurn(outgoing:false,text:proposal.reply)) }
                        if !proposal.review.isEmpty { self.plan = proposal }
                    }
                } catch let error as AssistantNetwork.Failure {
                    fail(error.text)
                    if case .invalidKey = error, let self, token == self.revision { self.refusedKey = true }
                }
                catch { fail(AssistantNetwork.Failure.offline.text) }
            }
        }
    }

    func apply(_ proposal: AssistantPlan, core: Friends, open: @escaping ([AssistantInstruction]) -> Void) {
        guard !busy, !saving, active == proposal.request.agent, proposal.id == plan?.id, core.ready, core.vault != nil,
              proposal.request.current(account:core.folderAccount,book:core.folderBook,choices:core.agentChoices) else {
            problem = "Your chats changed. Ask again to review a fresh suggestion."
            plan = nil
            return
        }
        let token = revision
        busy = true
        applying = true
        let finish: (String?) -> Void = { [weak self] error in
            guard let self, self.revision == token else { return }
            self.busy = false
            self.applying = false
            if let error { self.problem = error; return }
            self.note("The person applied this suggestion.")
            self.plan = nil
            let changes = proposal.instructions.filter { !$0.opens }
            if !changes.isEmpty {
                core.edit { $0.applyAssistant(changes) }
                core.flush()
                if changes.contains(where: { $0.control == .ringing }) { PushWake.shared.sync() }
            }
            open(proposal.instructions.filter(\.opens))
        }
        core.updateFolders(proposal.request.book, proposal:proposal, done:finish)
    }
}

extension AssistantSession {
    func disconnect() {
        close()
        agents.removeAll()
        active = nil
        saving = false
    }

    func select(_ agent: AssistantProfile) {
        guard !applying, !saving, agents.contains(agent), agent != active else { return }
        // With another model or other access it is still the same conversation.
        if agent.id != active?.id { close() }
        active = agent
    }

    private func install(_ rows: [JSON]) -> Bool {
        let next = rows.compactMap(AssistantProfile.init)
        guard next.count == rows.count, !next.isEmpty, Set(next.map(\.id)).count == next.count else { return false }
        agents = next
        select(next.first { $0.id == active?.id } ?? next[0])
        return true
    }

    func refresh(core: Friends) {
        let account = core.folderAccount
        let existing = epoch
        guard !account.isEmpty, core.ready, !saving else { return }
        core.call("assistant_agents",[:],showResultMessage:false, failure:{ _ in }) { [weak self] result in
            guard let self, core.folderAccount == account, self.epoch == existing, !self.saving else { return }
            _ = self.install(result.rows("agents"))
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
        change("assistant_agent_delete",fields:agent.reference,core:core) { error in
            if error == nil, let vault = core.vault { try? FileManager.default.removeItem(at:vault.conversation(agent.id)) }
            done(error)
        }
    }

    private func change(_ operation: String, fields: JSON, core: Friends, done: @escaping (String?) -> Void) {
        let account = core.folderAccount
        guard !applying, !saving, !account.isEmpty else { done("Wait for the current change."); return }
        resetPlan()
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
                self.select(profile)
                done(nil)
            } else if self.install(result.rows("agents")) {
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

    func turns(_ agent: String) throws -> [AssistantTurn] {
        let box = try AES.GCM.SealedBox(combined:Data(contentsOf:conversation(agent)))
        return try JSONDecoder().decode([AssistantTurn].self,from:AES.GCM.open(box,using:key,authenticating:context + Data(agent.utf8)))
    }

    func keep(_ turns: [AssistantTurn], _ agent: String) throws {
        let box = try AES.GCM.seal(JSONEncoder().encode(turns),using:key,authenticating:context + Data(agent.utf8))
        guard let data = box.combined else { throw VaultError.missingBox }
        var file = conversation(agent)
        try data.write(to:file,options:[.atomic,.completeFileProtection])
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try? file.setResourceValues(values)
    }
}
