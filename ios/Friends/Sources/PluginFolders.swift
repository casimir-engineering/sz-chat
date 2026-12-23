import SwiftUI

extension Friends {
    func resetApps() {
        appsRefresh?.cancel()
        appsRefresh = nil
        appsRequest = UUID()
        appsLoaded = false
        appsFailed = false
        apps = []
        linking = false
        appLaunch = nil
    }

    func refreshApps(now: Bool = false) {
        guard ready, supportsPlugins, !folderAccount.isEmpty, !linking else { return }
        appsRefresh?.cancel()
        let refresh = DispatchWorkItem { [weak self] in
            guard let self else { return }
            self.syncApps(nil)
        }
        appsRefresh = refresh
        if now { refresh.perform() }
        else { DispatchQueue.main.asyncAfter(deadline:.now() + .milliseconds(240),execute:refresh) }
    }

    func syncApps(_ app: LinkedApp?) {
        guard ready, supportsPlugins, !linking, !folderAccount.isEmpty else { return }
        let token = UUID()
        appsRequest = token
        var fields: JSON = [:]
        if let app {
            guard apps.contains(where:{ $0.id == app.id && $0.peer == app.peer && $0.linked == app.linked }) else { return }
            linking = true
            fields = ["app_id":app.id,"linked":!app.linked]
        }
        func failed() {
            guard appsRequest == token else { return }
            linking = false
            if app == nil { appsFailed = true }
            if app != nil { notice = "Couldn’t update this app. Check Chat folders." }
        }
        call(app == nil ? "plugin_apps" : "plugin_link",fields,showResultMessage:false,failure:{ _ in failed() }) { result in
            guard self.appsRequest == token, let apps = LinkedApp.directory(result) else { failed(); return }
            self.linking = false
            self.apps = apps
            self.appsLoaded = true
            self.appsFailed = false
            self.appRevision &+= 1
            PrivateNotifications.shared.deliver()
        }
    }

    func carrierName(_ app: LinkedApp) -> String {
        let peer = list.rows("rows").first { $0.text("conversation_id") == app.peer }
        return peer?.text("title").nonempty ?? app.peer
    }
}

struct PluginSettings: View {
    @EnvironmentObject var core: Friends
    @State private var pending: LinkedApp?

    var body: some View {
        Section("Linked apps") {
            if core.appsFailed {
                Button("Reload apps") { core.refreshApps(now:true) }
            } else if core.apps.isEmpty {
                Text("Apps appear here when a friend shares an app conversation.").foregroundStyle(.secondary)
            }
            ForEach(core.apps) { app in
                Button { pending = app } label: {
                    HStack(spacing:12) {
                        Image(systemName:"square.stack.fill").foregroundStyle(.tint)
                        VStack(alignment:.leading,spacing:3) {
                            Text(verbatim:app.name).foregroundStyle(.primary)
                            Text(verbatim:app.source).font(.caption).foregroundStyle(.secondary)
                            Text(verbatim:"From " + core.carrierName(app)).font(.subheadline).foregroundStyle(.secondary)
                        }
                        Spacer()
                        Text(app.linked ? "Unlink" : "Link").font(.subheadline.weight(.semibold))
                            .foregroundStyle(app.linked ? Color.red : Color.accentColor)
                    }.contentShape(Rectangle())
                }.buttonStyle(.plain)
            }
        }.disabled(core.linking)
            .alert(pending?.linked == true ? "Unlink app?" : "Link app?",
                   isPresented:Binding(get:{ pending != nil },set:{ if !$0 { pending = nil } }),presenting:pending) { app in
                Button(app.linked ? "Unlink" : "Link") { core.syncApps(app) }
                Button("Cancel",role:.cancel) {}
            } message: { app in
                let detail = app.linked ? "Keep app data and show the original chat again." :
                    "Show these conversations in a separate folder and hide the original chat."
                Text(verbatim:"\(app.name) · \(app.source)\nFrom \(core.carrierName(app))\n\n\(detail)")
            }
    }
}

struct UnreadBadge: View {
    let count: Int
    var body: some View {
        if count > 0 {
            Text(count > 999 ? "999+" : String(count))
                .font(.caption.bold().monospacedDigit()).fixedSize()
                .foregroundStyle(.white).padding(.horizontal,6)
                .frame(minWidth:21,minHeight:21)
                .background(.tint,in:Capsule())
                .accessibilityLabel("\(count) unread")
        }
    }
}

struct AppDirectoryRows: View {
    @EnvironmentObject var core: Friends
    let query: String
    let choose: (String) -> Void
    @Binding var manage: Bool

    var body: some View {
        if core.appsFailed {
            Button("Reload apps and chats") { core.refreshApps(now:true) }
        } else if query.isEmpty && core.apps.contains(where:{ !$0.linked }) {
            Button { manage = true } label: { Label("Apps available to link",systemImage:"square.stack.3d.up") }
        }
        ForEach(core.linkedApps.filter { query.isEmpty || $0.name.localizedCaseInsensitiveContains(query) }) { app in
            Button { choose(app.id) } label: {
                HStack(spacing:12) {
                    Image(systemName:"folder.fill").font(.title2).foregroundStyle(.white)
                        .frame(width:52,height:52).background(Color.accentColor.gradient,in:Circle())
                    VStack(alignment:.leading,spacing:4) {
                        Text(verbatim:app.name).font(.headline).lineLimit(1)
                        Text(verbatim:"\(app.count) \(app.count == 1 ? "chat" : "chats") · \(core.carrierName(app))")
                            .foregroundStyle(.secondary).font(.subheadline).lineLimit(1)
                    }
                    Spacer()
                    UnreadBadge(count:app.unread)
                    Image(systemName:"chevron.right").font(.caption.bold()).foregroundStyle(.tertiary)
                }.contentShape(Rectangle())
            }.buttonStyle(.plain)
        }
    }
}
