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
                                finish(core.nearby.isEmpty ? "PASS" : "Nearby retained after leaving")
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

    var body: some Scene {
        WindowGroup {
            Color.black.task {
                guard ProcessInfo.processInfo.arguments.contains("-noDiscovery") else { finish("Missing local flag"); return }
                for _ in 0..<200 {
                    if core.ready && !core.settings.isEmpty { run(); return }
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
