#if LOCAL_ONLY && targetEnvironment(simulator)
import SwiftUI

// Separate simulator entry point. Only the result leaves this test app's process.
@main
struct BindingProbe: App {
    @StateObject private var core = Friends.shared

    private func finish(_ message: String) {
        let result = FileManager.default.temporaryDirectory.appendingPathComponent("probe-result")
        try? message.write(to:result, atomically:true, encoding:.utf8)
    }

    private func run() {
        guard core.supportsCalls, core.supportsGroups, core.supportsOwnerGroups else { finish("Missing helper capabilities"); return }
        guard core.settings.object("notifications")["enabled"] != nil else {
            finish("Missing notification settings")
            return
        }
        core.call("set_focus", ["conversation_id":"group:probe"], failure:{ _ in finish("Group focus failed") }, done:{ _ in
            core.call("set_focus", ["conversation_id":NSNull()], failure:{ _ in finish("Focus reset failed") }, done:{ _ in
                checkCalls()
            })
        })
    }

    private func checkCalls() {
        core.call("call_poll", [:], failure:{ _ in finish("call_poll failed") }, done:{ response in
            guard response.text("state") == "idle", response["audio"] == nil, response["video"] == nil else {
                finish("Unexpected call state")
                return
            }
            // The helper sends a fresh snapshot before the subscribe reply.
            core.groupRows = [["probe":true]]
            core.call("subscribe", ["view":"groups"], failure:{ _ in finish("groups failed") }, done:{ reply in
                let id = reply.text("subscription")
                guard !id.isEmpty, core.groupRows.isEmpty else { finish("Missing initial groups snapshot"); return }
                core.call("unsubscribe", ["subscription":id], failure:{ _ in finish("unsubscribe failed") }, done:{ _ in
                    let first = UUID(), second = UUID()
                    core.watchNearby(true,owner:first)
                    core.watchNearby(true,owner:second)
                    core.watchNearby(false,owner:first)
                    Task { @MainActor in
                        for _ in 0..<100 {
                            if core.nearby["people"] != nil {
                                core.watchNearby(false,owner:second)
                                if core.nearby.isEmpty { folders() } else { finish("Nearby retained after leaving") }
                                return
                            }
                            try? await Task.sleep(for:.milliseconds(50))
                        }
                        finish("Missing Nearby snapshot")
                    }
                })
            })
        })
    }

    private func folders() {
        guard let book = core.folderBook, core.supportsFolders, let profile = core.assistant.active,
              let request = AssistantRequest(prompt:"Create a sample folder and enable the privacy note",agent:profile,
                                             account:core.folderAccount,book:book,once:AssistantContext(),choices:[],
                                             history:[],options:AssistantControl.allCases)
        else { finish("Missing initial folder snapshot"); return }
        core.call("assistant_prepare", request.fields, failure:{ _ in finish("Request preparation failed") }) { result in
            let body = result.object("body")
            // Check request construction locally. This probe never starts a network task.
            guard let wire = try? AssistantNetwork.request(body:body,key:"local-only"),
                  wire.url?.host == "openrouter.ai", wire.httpMethod == "POST" else {
                finish("Invalid request envelope"); return
            }
            var fields = request.fields
            let ticket = result.text("ticket")
            fields["ticket"] = ticket
            fields["content"] = #"{"reply":"Review these changes","actions":[{"op":"create","folder":"","name":"Test","chats":[]}],"controls":[{"id":"set_debug","chats":[],"value":"on"},{"id":"theme","value":"night","chats":[]}]}"#
            core.call("assistant_plan",fields,failure:{_ in finish("Plan failed")}) { response in
                guard let plan = AssistantPlan(response,request:request,ticket:ticket), plan.review.count == 3, plan.actions.count == 2,
                      plan.actions.last?.text("op") == "setting", plan.instructions.first?.control == .theme,
                      !core.settings.object("mesh").flag("debug"), core.folderBook == book else {
                    finish("Unexpected review"); return
                }
                core.updateFolders(book,proposal:plan) { error in
                    guard error == nil, let next = core.folderBook, next.canUndo,
                          next.folders.last?.name == "Test" else { finish("Apply failed"); return }
                    core.updateFolders(next,undo:true) { error in
                        guard error == nil, core.folderBook?.canUndo == false, core.folderBook?.folders == book.folders else {
                            finish("Undo failed"); return
                        }
                        navigationOnly()
                    }
                }
            }
        }
    }

    private func navigationOnly() {
        guard let book = core.folderBook, let agent = core.assistant.active,
              let request = AssistantRequest(prompt:"Where can I check the version?",agent:agent,
                                             account:core.folderAccount,book:book,once:AssistantContext(),
                                             choices:[],history:[],options:AssistantControl.allCases)
        else { finish("Missing updater request"); return }
        core.call("assistant_prepare",request.fields,failure:{ _ in finish("Navigation preparation failed") }) { result in
            let ticket = result.text("ticket")
            var fields = request.fields
            fields["ticket"] = ticket
            fields["content"] = #"{"reply":"Check App updates","actions":[],"controls":[{"id":"updates","chats":[],"value":""}]}"#
            core.call("assistant_plan",fields,failure:{ _ in finish("Navigation planning failed") }) { result in
                guard let plan = AssistantPlan(result,request:request,ticket:ticket), plan.actions.isEmpty,
                      plan.instructions.count == 1, plan.instructions.first?.control == .updates,
                      plan.instructions.first?.opens == true else { finish("Navigation review failed"); return }
                core.updateFolders(book,proposal:plan) { error in
                    guard error == nil, let next = core.folderBook, next.folders == book.folders,
                          !next.canUndo else { finish("Navigation approval failed"); return }
                    var replay = agent.reference
                    replay["actions"] = [JSON]()
                    replay["agent"] = true
                    replay["revision"] = next.revision
                    replay["ticket"] = ticket
                    core.call("chat_folders_apply",replay,showResultMessage:false,failure:{ _ in agents() }) { _ in
                        finish("Navigation ticket reused")
                    }
                }
            }
        }
    }

    private func agents() {
        let session = core.assistant
        let previous = session.active
        session.key = "test-only"
        session.turns = [AssistantTurn(outgoing:true,text:"Private")]
        session.save(nil,name:"Test agent",model:AssistantSession.defaultModel,grant:AssistantContext(all:true,titles:true),core:core) { error in
            guard error == nil, let agent = session.active, agent.id != previous?.id, agent.scope.all,
                  session.key.isEmpty, session.turns.isEmpty else { finish("Agent isolation failed"); return }
            session.key = "temporary"
            session.save(agent,name:agent.name,model:agent.model,grant:AssistantContext(),core:core) { error in
                guard error == nil, let revoked = session.active, revoked.id == agent.id, revoked.version > agent.version,
                      !revoked.scope.set, session.key.isEmpty else { finish("Revoke failed"); return }
                session.delete(revoked,core:core) { error in
                    guard error == nil, session.active == previous, session.agents.count == 1 else {
                        finish("Delete failed"); return
                    }
                    finish("PASS")
                }
            }
        }
    }

    var body: some Scene {
        WindowGroup {
            Color.black.task {
                guard ProcessInfo.processInfo.arguments.contains("-noDiscovery") else { finish("Missing local flag"); return }
                for _ in 0..<200 {
                    if core.ready && !core.settings.isEmpty && core.assistant.active != nil && core.folderBook != nil { run(); return }
                    try? await Task.sleep(for:.milliseconds(50))
                }
                finish("Helper startup timeout")
            }
        }
    }
}
#else
#error("The binding probe requires a LOCAL_ONLY iOS simulator target")
#endif
