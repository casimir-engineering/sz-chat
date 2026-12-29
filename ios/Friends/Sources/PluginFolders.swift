import PhotosUI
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
        connectionsRefresh?.cancel()
        connectionsRequest = UUID()
        connections = []
        connectionsLoaded = false
        pluginsRevision = nil
    }

    /// Folders keep the chats of an unlinked app and channels that were left without showing them.
    func shows(_ id: String) -> Bool {
        if ChannelChat.isRef(id) { return list.isEmpty || list.rows("rows").contains { $0.text("conversation_id") == id } }
        return !LinkedChat.isRef(id) || linkedApps.contains { LinkedChat.inApp(id,$0.id) }
    }

    var openConnections: [AppConnection] {
        connections.filter { $0.pending || ($0.ended && !dismissedConnections.contains($0.source)) }
    }

    func connect(_ code: AppCode, failure: @escaping () -> Void) {
        call("plugin_connect",code.fields,showResultMessage:false,failure:{ _ in failure() }) { _ in
            self.dismissedConnections.remove(code.source)
            self.connections = self.connections.filter { !$0.pending && $0.source != code.source } + [AppConnection(code)]
            self.refreshConnections()
        }
    }

    private func connectionsReady() {
        guard !connectionsLoaded else { return }
        connectionsLoaded = true
        PrivateNotifications.shared.deliver()
    }

    func refreshConnections() {
        connectionsRefresh?.cancel()
        guard ready, supportsLinkedChats else { return }
        let token = UUID()
        connectionsRequest = token
        call("plugin_connections",[:],showResultMessage:false,failure:{ _ in
            if self.connectionsRequest == token { self.connectionsReady() }
        }) { reply in
            guard self.connectionsRequest == token else { return }
            let waiting = Set(self.connections.filter(\.pending).map(\.source))
            let next = reply.rows("connections").compactMap(AppConnection.init)
            if self.connections != next { self.connections = next }
            self.connectionsReady()
            if next.contains(where:{ $0.status == .connected && waiting.contains($0.source) }) { self.refreshApps(now:true) }
            guard next.contains(where:\.pending), UIApplication.shared.applicationState == .active else { return }
            let refresh = DispatchWorkItem { [weak self] in self?.refreshConnections() }
            self.connectionsRefresh = refresh
            DispatchQueue.main.asyncAfter(deadline:.now() + .seconds(self.pluginsRevision == nil ? 2 : 15),execute:refresh)
        }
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
            pluginsRevision = nil
            if app == nil { appsFailed = true }
            if app != nil { notice = "Couldn’t update this app. Check Linked apps." }
        }
        call(app == nil ? "plugin_apps" : "plugin_link",fields,showResultMessage:false,failure:{ _ in failed() }) { result in
            guard self.appsRequest == token, let apps = LinkedApp.directory(result) else { failed(); return }
            self.linking = false
            self.apps = apps
            self.appsLoaded = true
            self.appsFailed = false
            self.appRevision &+= 1
            // At the start they were asked for together with the apps.
            if self.connectionsLoaded { self.refreshConnections() }
            PrivateNotifications.shared.deliver()
        }
    }

    /// The friend who shares the app, if that isn’t the app itself.
    func carrierName(_ app: LinkedApp) -> String? {
        let name = list.rows("rows").first { $0.text("conversation_id") == app.peer }?.text("title").nonempty
        return name == app.name ? nil : name
    }
}

struct LinkedApps: View {
    var body: some View { List { PluginSettings() }.leadsToRow().screen("Linked apps").navigationBarTitleDisplayMode(.inline).scanButton(app:true) }
}

private struct PluginSettings: View {
    @EnvironmentObject var core: Friends
    @ObservedObject private var own = Translation.shared
    @State private var pending: LinkedApp?
    @State private var query = ""

    var body: some View {
        let shown = core.apps.filter { PickMatch.matches(query,$0.name,core.carrierName($0) ?? "") }
        Section {
            PickSearch(query:$query,count:core.apps.count)
            if shown.isEmpty && !query.isEmpty { NothingFound() }
            if core.appsFailed {
                Button(words:"Reload apps") { core.refreshApps(now:true) }
            } else if core.apps.isEmpty {
                Text(core.supportsLinkedChats ? "To add an app, scan the QR code it shows." :
                        "Apps appear here when a friend shares an app conversation.").foregroundStyle(.secondary)
            }
            ForEach(shown) { app in
                HStack(spacing:12) {
                AppPicture(app:app)
                Button { pending = app } label: {
                    HStack(spacing:12) {
                        VStack(alignment:.leading,spacing:3) {
                            Text(verbatim:app.name).foregroundStyle(.primary)
                            if let friend = core.carrierName(app) {
                                Text(verbatim:"From " + friend).font(.subheadline).foregroundStyle(.secondary)
                            }
                        }.alignmentGuide(.listRowSeparatorLeading) { $0[.leading] }
                        Spacer()
                        Text(app.linked ? "Unlink" : "Link").font(.subheadline.weight(.semibold))
                            .foregroundStyle(app.linked ? Color.red : Color.accentColor)
                    }.contentShape(Rectangle())
                }.buttonStyle(.plain)
                }.listRowSeparator(AppTranslation.shows(app,own.state) ? .hidden : .automatic,edges:.bottom)
                AppTranslation(app:app)
                OlderSetting(app:app)
            }
        } footer: {
            if shown.contains(where:{ AppTranslation.shows($0,own.state) }) {
                Text("What others write there is shown in \(Translation.name(own.state.text("to").nonempty ?? "en")).")
            }
        }.disabled(core.linking)
            .alert(pending?.linked == true ? "Unlink app?" : "Link app?",
                   isPresented:Binding(get:{ pending != nil },set:{ if !$0 { pending = nil } }),presenting:pending) { app in
                Button(app.linked ? "Unlink" : "Link",role:app.linked ? .destructive : nil) { core.syncApps(app) }
                Button("Cancel",role:.cancel) {}
            } message: { app in
                let detail = app.linked ? "Its conversations disappear from SZ Chat on this device. Link it again to bring them back." :
                    "Its conversations will appear in SZ Chat, in their own tab."
                Text(verbatim:app.linked ? detail : core.carrierName(app).map { "\(detail)\nFrom \($0)" } ?? detail)
            }
    }
}

/// The app’s picture. It is its own button when it can be changed.
private struct AppPicture: View {
    @EnvironmentObject var core: Friends
    let app: LinkedApp
    @State private var choosing = false
    @State private var picked: PhotosPickerItem?

    private func paint(_ photo: ProfilePhoto?) {
        core.setPicture(photo,of:["app_id":app.id]) { if !$0 { core.notice = "Couldn’t change the picture. Try again." } }
    }

    var body: some View {
        if core.sharesFolders {
            Menu {
                Button { choosing = true } label: { Label("Choose picture",systemImage:"photo").shown() }
                if app.ownIcon {
                    Button { paint(nil) } label: { Label("Use the app’s own picture",systemImage:"arrow.uturn.backward").shown() }
                }
            } label: {
                AppIcon(name:app.name,size:32,icon:app.icon).overlay(alignment:.bottomTrailing) {
                    Image(systemName:"pencil.circle.fill").shown().font(.system(size:14)).symbolRenderingMode(.palette)
                        .foregroundStyle(.white,Color.accentColor).offset(x:4,y:3)
                }
            }.accessibilityLabel("Change picture of \(app.name)")
                .photosPicker(isPresented:$choosing,selection:$picked,matching:.images)
                .task(id:picked) {
                    guard let item = picked else { return }
                    let photo = await item.portrait()
                    guard !Task.isCancelled else { return }
                    picked = nil
                    if let photo { paint(photo) } else { core.notice = "Couldn’t open that picture. Choose another one." }
                }
        } else { AppIcon(name:app.name,size:32,icon:app.icon) }
    }
}

/// The icon an app brings itself, or its first letter.
struct AppIcon: View {
    let name: String
    let size: CGFloat
    var icon = ""

    var body: some View {
        ZStack {
            if let image = ChatPictures.image(icon) {
                Image(uiImage:image).resizable().scaledToFill()
            } else {
                Circle().fill(Color.accentColor)
                Text(verbatim:String(name.prefix(1)).uppercased())
                    .font(.system(size:size * 0.5,weight:.semibold)).foregroundStyle(.white)
            }
        }.frame(width:size,height:size).clipShape(Circle()).accessibilityHidden(true)
    }
}

/// Apps being connected, and those that need a new code.
struct ConnectionRows: View {
    @EnvironmentObject var core: Friends
    var body: some View {
        ForEach(core.openConnections) { item in
            HStack(spacing:12) {
                AppIcon(name:item.name,size:52)
                VStack(alignment:.leading,spacing:4) {
                    Text(verbatim:item.name).font(.headline).lineLimit(1)
                    Text(item.ended ? "Not connected. Show a new code and scan it." :
                            item.status == .requested ? "Connecting… Keep its code on screen." : "Connecting…")
                        .font(.subheadline).foregroundStyle(.secondary)
                }
                Spacer()
                if item.ended {
                    Button { core.dismissedConnections.insert(item.source) } label: {
                        Image(systemName:"xmark").shown().foregroundStyle(.secondary).frame(width:44,height:44)
                    }.buttonStyle(.borderless).accessibilityLabel("Remove \(item.name)")
                } else { ProgressView() }
            }.listRowBackground(Color.clear)
        }
    }
}

struct UnreadBadge: View {
    let count: Int
    var quiet = false
    var words: String?
    var body: some View {
        if count > 0 {
            Text(count > 999 ? "999+" : String(count)).shown()
                .font(.caption.bold().monospacedDigit()).fixedSize()
                .foregroundStyle(.white).padding(.horizontal,6)
                .frame(minWidth:21,minHeight:21)
                .background(quiet ? AnyShapeStyle(Color(uiColor:UIColor { UIColor(rgb:$0.userInterfaceStyle == .dark ? 0x666666 : 0xB6B6BB) })) : AnyShapeStyle(.tint),in:Capsule())
                .accessibilityLabel(words ?? "\(count) unread")
        }
    }
}

struct AppDirectoryRows: View {
    @EnvironmentObject var core: Friends
    let query: String
    @Binding var manage: Bool

    var body: some View {
        if core.appsFailed {
            Button(words:"Reload apps and chats") { core.refreshApps(now:true) }
        } else if query.isEmpty && core.apps.contains(where:{ !$0.linked }) {
            Button { manage = true } label: { Label("Apps available to link",systemImage:"square.grid.2x2").shown() }
        }
    }
}
