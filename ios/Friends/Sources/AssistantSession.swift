import SwiftUI

final class AssistantSession: ObservableObject {
    static let defaultModel = "openai/gpt-4.1-mini"
    @Published var key = ""
    @Published private(set) var agents: [AssistantProfile] = []
    @Published private(set) var active: AssistantProfile?
    @Published private(set) var epoch = UUID()
    @Published var saving = false
    var model: String { active?.model ?? Self.defaultModel }
    @Published var turns: [AssistantTurn] = []
    @Published var plan: AssistantPlan?
    @Published var busy = false
    @Published var applying = false
    @Published var problem: String?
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
    }

    func clear() {
        resetPlan()
        key = ""
        epoch = UUID()
        turns.removeAll()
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
        turns.append(AssistantTurn(outgoing:true,text:request.prompt))
        func fail(_ text: String) {
            guard self.revision == token else { return }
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
            self.network = Task { @MainActor [weak self] in
                do {
                    try Task.checkCancellation()
                    let content = try await AssistantNetwork.send(body:result.object("body"), key:credential)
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
                        if !proposal.reply.isEmpty { self.turns.append(AssistantTurn(outgoing:false,text:proposal.reply)) }
                        if !proposal.review.isEmpty { self.plan = proposal }
                    }
                } catch let error as AssistantNetwork.Failure { fail(error.text) }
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
        clear()
        agents.removeAll()
        active = nil
        saving = false
    }

    func select(_ agent: AssistantProfile) {
        guard !applying, !saving, agents.contains(agent), agent != active else { return }
        clear()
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
        change("assistant_agent_delete",fields:agent.reference,core:core,done:done)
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
