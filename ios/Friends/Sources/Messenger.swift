import SwiftUI

@main
struct Messenger: App {
    @UIApplicationDelegateAdaptor(PrivacyDelegate.self) private var privacy
    @Environment(\.scenePhase) private var phase
    @StateObject private var core = Friends.shared

    @State private var path: [ChatDestination] = []

    var body: some Scene {
        WindowGroup {
            NavigationStack(path:$path) {
                ChatList { path.append(ChatDestination(conversation: $0)) }
                    .navigationDestination(for: ChatDestination.self) {
                        Chat(id: $0.conversation, initialMessage: $0.message)
                            .id($0.conversation)
                    }
            }
            .environmentObject(core)
            .modifier(AppearanceModifier())
            .onReceive(core.alertDestination) { destination in
                path = destination.isEmpty ? [] : [ChatDestination(conversation: destination)]
            }
            .privacySensitive()
            .overlay {
                if phase != .active {
                    Color(uiColor: .systemBackground).ignoresSafeArea()
                        .overlay(Image(systemName: "lock.fill").font(.largeTitle).foregroundStyle(.secondary))
                }
            }
            .alert("SZ Chat", isPresented: Binding(get: { core.notice != nil }, set: { if !$0 { core.notice = nil } })) {
                Button("OK") { core.notice = nil }
            } message: { Text(core.notice ?? "") }
            .onChange(of:core.supportsCalls, initial:true) { _,_ in DirectCalls.shared.lifecycle(phase) }
            .onChange(of: phase, initial:true) { _, phase in
                DirectCalls.shared.lifecycle(phase)
                core.sceneChanged(active: phase == .active)
                PushWake.shared.focus(phase == .active)
                if phase == .inactive { core.flush() }
                if phase == .active {
                    AppUpdates.shared.check()
                    FriendsNotifications.shared.report()
                    PrivateNotifications.shared.deliver()
                }
            }
        }
        #if SZ_ADHOC
        .backgroundTask(.appRefresh(AppUpdates.refreshID)) {
            await AppUpdates.shared.refresh()
        }
        #endif
    }
}

struct Avatar: View {
    let row: JSON
    var body: some View {
        let avatar = row.object("avatar")
        let color = UInt32(avatar.text("color").dropFirst(), radix: 16) ?? 0x3498db
        ZStack {
            Circle().fill(Color(uiColor: UIColor(rgb: color)).gradient)
            if GroupChat.rawID(row.text("conversation_id")) != nil {
                Image(systemName:"person.3.fill").font(.title2)
            } else if row.text("conversation_id") == "you" {
                Image(systemName: "bookmark").font(.title2)
            } else {
                Text(avatar.text("initials")).font(.headline)
            }
        }
        .frame(width: 52, height: 52).foregroundStyle(.white).accessibilityHidden(true)
    }
}

private struct ChatRow: Identifiable {
    let id: String
    let data: JSON
}

struct ChatList: View {
    let open: (String) -> Void
    @State private var creating = false
    @State private var adding = false
    private var allRows: [JSON] { core.groupRows + core.personRows }
    @State private var appID: String?
    private var activeApp: LinkedApp? { core.linkedApps.first(where: { $0.id == appID }) }
    private var showTabs: Bool { !showArchive && (!core.linkedApps.isEmpty || core.folderBook?.folders.isEmpty == false) }

    private func openApp(_ id: String) {
        finishSelection()
        currentFolder = nil
        showArchive = false
        appID = id
    }
    @EnvironmentObject var core: Friends
    @State private var query = ""
    @State private var showArchive = false
    @State private var currentFolder: String?
    @State private var selecting = false
    @State private var selected: Set<String> = []
    @State private var editor: FolderEdit?
    @State private var assistantChats: [String]?
    @State private var manage = false
    private var chosen: ChatFolder? { core.folderBook?.folder(currentFolder) }
    @StateObject private var history = HistorySearchModel()

    private var archivedCount: Int {
        allRows.filter { core.local.archived.contains($0.text("conversation_id")) }.count
    }

    private var rows: [ChatRow] {
        let ids = chosen?.ids
        let visible = allRows.filter {
            guard ids?.contains($0.text("conversation_id")) ?? true else { return false }
            return query.isEmpty || $0.text("title").localizedCaseInsensitiveContains(query) ||
                $0.text("subtitle").localizedCaseInsensitiveContains(query)
        }
        let byID = Dictionary(visible.map { ($0.text("conversation_id"), $0) }, uniquingKeysWith: { first, _ in first })
        return core.local.ordered(visible.map { $0.text("conversation_id") }, archive: showArchive)
            .compactMap { id in byID[id].map { ChatRow(id: id, data: $0) } }
    }

    @ViewBuilder private var friendRows: some View {
            ForEach((selecting || chosen != nil ? [] : core.list.rows("join_requests")).indices, id: \.self) { i in
                let item = core.list.rows("join_requests")[i]
                VStack(alignment: .leading, spacing: 8) {
                    Text(item.text("title")).bold()
                    Text(item.text("subtitle"))
                    if !item.text("code").isEmpty {
                        Text(item.text("code")).font(.title2.monospacedDigit())
                        Text(item.text("code_note")).font(.footnote)
                    }
                    Actions(item: item, key: "join_id")
                }
            }
            if !selecting && (showArchive || archivedCount > 0) {
                Button { showArchive.toggle() } label: {
                    Label(showArchive ? "All chats" : "Archived (\(archivedCount))",
                          systemImage: showArchive ? "bubble.left.and.bubble.right" : "archivebox")
                }
            }
            if core.supportsPlugins && !selecting && !showArchive && chosen == nil {
                AppDirectoryRows(query:query,choose:openApp,manage:$manage)
            }
            ForEach(rows) { entry in
                if selecting {
                    if entry.id != "you", !entry.data.flag("blocked") {
                        Button {
                            if !selected.insert(entry.id).inserted { selected.remove(entry.id) }
                        } label: {
                            HStack {
                                Image(systemName:selected.contains(entry.id) ? "checkmark.circle.fill" : "circle")
                                    .font(.title2).foregroundStyle(selected.contains(entry.id) ? Color.accentColor : .secondary)
                                chatRow(entry).foregroundStyle(.primary)
                            }.contentShape(Rectangle())
                        }.accessibilityAddTraits(selected.contains(entry.id) ? .isSelected : [])
                    }
                } else { link(entry) }
            }
            if !selecting, !query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty, core.ready {
                Section("Messages") {
                    HistoryResults(model: history, archivedOnly: showArchive, folderIDs: chosen?.ids)
                }
            }
    }

    var body: some View {
        List {
            if let app = activeApp, !selecting {
                AppThreadRows(app:app,query:query).id(app.id)
            } else { friendRows }
        }
        .task(id: activeApp == nil && !selecting ? query : "") {
            await history.update(activeApp == nil && !selecting ? query : "", in: nil, core: core)
        }
        .safeAreaInset(edge:.top, spacing:0) {
            if showTabs && !selecting {
                FolderTabs(folders:core.folderBook?.folders ?? [],selected:$currentFolder,apps:core.linkedApps,appID:$appID)
            }
        }
        .onChange(of:core.appLaunch,initial:true) { _,id in
            guard let id else { return }
            openApp(id)
            core.appLaunch = nil
        }
        .onChange(of:core.apps) { _,_ in
            if activeApp == nil { appID = nil }
            selected.subtract(core.carrierIDs)
        }
        .safeAreaInset(edge:.bottom) {
            if selecting { selectionBar }
        }
        .onChange(of:core.folderBook) { _,next in
            if next?.folder(currentFolder) == nil { currentFolder = nil }
        }
        .onChange(of:core.folderAccount) { _,_ in
            finishSelection()
            currentFolder = nil
            appID = nil
            assistantChats = nil
        }
        .onChange(of: core.ready) { _, ready in if !ready { query = "" } }
        .listStyle(.plain)
        .scrollContentBackground(.hidden)
        .background(Wallpaper(chat: false).ignoresSafeArea())
        .overlay {
            if !core.ready { ProgressView().accessibilityLabel("Starting SZ Chat") }
            else if let folder = chosen, rows.isEmpty && query.isEmpty && !showArchive && !selecting {
                ContentUnavailableView {
                    Label("No chats here",systemImage:"folder")
                } actions: {
                    Button("Edit folder") {
                        if let book = core.folderBook { editor = FolderEdit(book:book,folder:folder,selected:folder.ids) }
                    }
                }
            } else if (!core.supportsPlugins || (core.appsLoaded && core.apps.isEmpty)) && !selecting && rows.isEmpty && archivedCount == 0 && !showArchive && core.list.rows("join_requests").isEmpty {
                if query.isEmpty {
                    ContentUnavailableView {
                        Label("Start a conversation", systemImage: "bubble.left.and.bubble.right")
                    } description: {
                        Text("Add a friend by ID or find someone nearby.")
                    } actions: {
                        NavigationLink("Add a friend") { AddFriend() }.buttonStyle(.borderedProminent)
                        NavigationLink("Use an existing profile") { Join() }
                    }
                }
            }
        }
        .navigationDestination(isPresented:$adding) { AddFriend() }
        .sheet(isPresented:$creating) { NewGroup(open:open) }
        .searchable(text: $query)
        .sheet(item:$editor) { FolderEditor(edit:$0) }
        .navigationDestination(isPresented:$manage) { FolderManager() }
        .navigationDestination(item:$assistantChats) { AssistantChat(session:core.assistant,selected:Set($0)) }
        .navigationBarTitleDisplayMode(showTabs ? .inline : .large)
        .navigationTitle(selecting ? "\(selected.count) selected" : showArchive ? "Archived" : "Chats")
        .toolbar {
            ToolbarItemGroup(placement:.topBarLeading) {
                if selecting { Button("Cancel") { finishSelection() } }
                else {
                    NavigationLink { Profile() } label: { Label("Settings",systemImage:"gearshape") }
                    if core.supportsFolders {
                        Menu {
                            if activeApp == nil {
                                Button { selecting = true } label: { Label("Select chats",systemImage:"checkmark.circle") }
                            }
                            Button { manage = true } label: { Label("Chat folders",systemImage:"folder") }
                        } label: { Text("Edit") }
                    }
                }
            }
            ToolbarItemGroup(placement:.topBarTrailing) {
                if selecting {
                    Button("Select shown") {
                        selected.formUnion(rows.filter { $0.id != "you" && !$0.data.flag("blocked") }.map(\.id))
                    }
                } else {
                    if core.supportsFolders {
                        Button { assistantChats = [] } label: { Label("Assistant",systemImage:"sparkles") }
                    }
                    if core.supportsGroups {
                        Menu {
                            Button { adding = true } label: { Label("Add friends",systemImage:"person.badge.plus") }
                            Button { creating = true } label: { Label("New group",systemImage:"person.3") }
                        } label: { Label("New chat",systemImage:"square.and.pencil") }
                    } else {
                        NavigationLink { AddFriend() } label: { Label("Add friends",systemImage:"person.badge.plus") }
                    }
                }
            }
        }
    }

    private func finishSelection() {
        selecting = false
        selected.removeAll()
        query = ""
    }

    private var selectionBar: some View {
        HStack {
            if let book = core.folderBook {
                Menu {
                    Button("New folder") { editor = FolderEdit(book:book, selected:selected); finishSelection() }
                    ForEach(book.folders) { folder in
                        Button(folder.name) {
                            core.updateFolders(book, actions:[["op":"add","folder_id":folder.id,"chat_ids":selected.sorted()]]) { error in
                                if let error { core.notice = error }
                                else { currentFolder = folder.id; showArchive = false; finishSelection() }
                            }
                        }
                    }
                } label: { Label("Add to folder",systemImage:"folder.badge.plus") }
            }
            Spacer()
            Button {
                assistantChats = selected.sorted()
                finishSelection()
            } label: { Label("Assistant",systemImage:"sparkles") }
                .disabled(!selected.isSubset(of:Set(core.agentChoices.map(\.id))))
        }.disabled(selected.isEmpty || core.editingFolders).padding().background(.bar)
    }

    private func chatRow(_ entry: ChatRow) -> some View {
        let row = entry.data
        let pinned = core.local.pinned.contains(entry.id)
        let draft = core.local.drafts[entry.id]
        return HStack(spacing: 12) {
            Avatar(row: row)
            VStack(alignment: .leading, spacing: 4) {
                HStack {
                    Text(row.text("title")).font(.headline).lineLimit(1)
                    Spacer()
                    if pinned { Image(systemName: "pin.fill").font(.caption).foregroundStyle(.secondary).accessibilityLabel("Pinned") }
                    Text(row.text("time_label")).font(.caption).foregroundStyle(.secondary)
                }
                HStack {
                    if let draft {
                        Text(verbatim: "Draft · " + (draft.body.isEmpty ? draft.quote : draft.body))
                            .foregroundStyle(.orange).lineLimit(2).font(.subheadline)
                    } else {
                        Text(row.text("subtitle")).foregroundStyle(.secondary).lineLimit(2).font(.subheadline)
                    }
                    Spacer()
                    RouteBadge(row.object("route"))
                    if let unread = row["unread_count"] as? Int, unread > 0 {
                        UnreadBadge(count:unread)
                    } else if row.flag("unread") {
                        Circle().fill(.tint).frame(width: 10, height: 10).accessibilityLabel("Unread")
                    }
                }
            }
        }
    }

    private func link(_ entry: ChatRow) -> some View {
        let pinned = core.local.pinned.contains(entry.id)
        return NavigationLink(value: ChatDestination(conversation:entry.id)) { chatRow(entry) }
            .contextMenu {
                if core.supportsFolders, entry.id != "you", !entry.data.flag("blocked") {
                    Button { selected = [entry.id]; selecting = true } label: {
                        Label("Select chats",systemImage:"checkmark.circle")
                    }
                    if let book = core.folderBook {
                        Button { editor = FolderEdit(book:book,selected:[entry.id]) } label: {
                            Label("New folder",systemImage:"folder.badge.plus")
                        }
                    }
                }
            }
            .listRowBackground(Color.clear)
            .swipeActions(edge: .leading) {
                Button {
                    if showArchive && archivedCount == 1 { showArchive = false }
                    core.edit { $0.togglePin(entry.id) }
                } label: {
                    Label(pinned ? "Unpin" : "Pin", systemImage: pinned ? "pin.slash" : "pin")
                }.tint(.orange)
            }
            .swipeActions(edge: .trailing) {
                Button {
                    if showArchive && archivedCount == 1 { showArchive = false }
                    core.edit { $0.toggleArchive(entry.id) }
                } label: {
                    Label(showArchive ? "Unarchive" : "Archive", systemImage: "archivebox")
                }.tint(.blue)
            }
    }

}

struct Profile: View {
    @EnvironmentObject var core: Friends
    @State private var editing = false
    @State private var name = ""
    @State private var saving = false
    @State private var account = ""

    var body: some View {
        let id = core.profile.object("id").text("friends_id")
        let displayName = core.profile.object("name").text("value")
        Form {
            Section {
                ProfilePhotoPicker(avatar: core.profile.object("picture").object("avatar"), account: id)
                    .frame(maxWidth: .infinity)
            }
            Section("Your profile") {
                Button {
                    account = id
                    name = displayName
                    editing = true
                } label: {
                    LabeledContent("Display name", value: displayName.isEmpty ? "Set name" : displayName)
                }.foregroundStyle(.primary).disabled(saving || id.isEmpty)
                if !id.isEmpty {
                    LabeledContent("Friends ID", value: id)
                    NavigationLink { MyFriendsQR() } label: { Label("My QR code", systemImage: "qrcode") }
                }
            }
            Section {
                NavigationLink { LinkedDevices() } label: { Label("Devices", systemImage: "iphone.and.arrow.forward") }
                if core.supportsFolders {
                    NavigationLink { FolderManager() } label: { Label("Chat folders",systemImage:"folder") }
                    NavigationLink { AssistantChat(session:core.assistant) } label: { Label("Assistant chat",systemImage:"sparkles") }
                }
                NavigationLink { AppearancePane() } label: { Label("Appearance", systemImage: "paintpalette.fill") }
                AppUpdateRow()
                NavigationLink { NotificationsSettings() } label: { Label("Notifications and sounds", systemImage: "bell.badge") }
                if core.supportsMesh, !core.settings.object("mesh").isEmpty {
                    NavigationLink { RelaySettings() } label: {
                        Label("Bluetooth relays", systemImage: "antenna.radiowaves.left.and.right")
                    }
                }
            }
            if core.supportsMesh, core.settings.object("mesh")["debug"] != nil {
                Section {
                    Toggle(isOn: Binding(get: { core.settings.object("mesh").flag("debug") },
                                         set: { core.setRelay("debug", $0) })) {
                        Label("Debug mode", systemImage: "ladybug")
                    }.disabled(core.savingRelay)
                } footer: {
                    Text("Show a privacy note in message info.")
                }
            }
            ProfileLinks()
        }
        .navigationTitle("Settings")
        .alert("Display name", isPresented: $editing) {
            TextField("Display name", text: $name).textInputAutocapitalization(.words)
            Button("Save") {
                guard core.ready, account == core.profile.object("id").text("friends_id") else { return }
                saving = true
                core.call("set_name", ["name": name.trimmingCharacters(in: .whitespacesAndNewlines)], failure: {
                    saving = false
                    core.notice = $0.text("message").nonempty ?? "Couldn’t save your name."
                }, done: { _ in saving = false })
            }.disabled(name.trimmingCharacters(in: .whitespacesAndNewlines).count > 40)
            Button("Cancel", role: .cancel) {}
        }
    }
}

struct Join: View {
    @EnvironmentObject var core: Friends
    @Environment(\.dismiss) private var dismiss
    @State private var id = ""
    @State private var code = ""
    @State private var busy = false
    @State private var confirmingReset = false
    @State private var error = ""

    var body: some View {
        let data = core.join
        let offer = core.settings.object("join").isEmpty ? core.list.object("join") : core.settings.object("join")
        let reset = offer.object("action")
        Form {
            if !data.text("message").isEmpty {
                Text(data.text("message")).foregroundStyle(.secondary)
            }
            if !data.object("id_field").isEmpty {
                Section("Existing profile") {
                    TextField("Friends ID", text: $id).autocorrectionDisabled().textInputAutocapitalization(.never)
                    FriendsIDScanControls(id: $id)
                    Button("Continue") { submit("join_profile", ["friends_id": FriendsID.typed(id)]) }
                        .disabled(FriendsID.typed(id).isEmpty)
                }
            } else if reset.text("action") == "reset_friends", !reset.object("confirm").isEmpty {
                Button(reset.text("label"), role: .destructive) { confirmingReset = true }
            }
            if !data.object("code_field").isEmpty {
                Section("Approval code") {
                    TextField("8-digit code", text: $code).keyboardType(.numberPad)
                        .onChange(of: code) { code = String(code.filter { "0123456789".contains($0) }.prefix(8)) }
                    Button("Join") { submit("enter_join_code", ["code": code]) }
                        .disabled(!data.object("code_field").flag("enabled") || code.count != 8)
                }
            }
            if data.rows("actions").contains(where: { $0.text("action") == "cancel_join" }) {
                Button("Cancel linking", role: .cancel) { submit("cancel_join") { dismiss() } }
            }
            if data.text("state") == "joined" { Button("Done") { dismiss() } }
            if !error.isEmpty { Text(error).foregroundStyle(.red) }
        }
        .disabled(!core.ready || busy)
        .navigationTitle("Link a device")
        .onChange(of: data.text("state")) { error = "" }
        .alert(reset.object("confirm").text("title"), isPresented: $confirmingReset) {
            Button(reset.object("confirm").text("confirm_label").nonempty ?? "Reset", role: .destructive) {
                guard reset.text("action") == "reset_friends", reset.text("then") == "open_join" else { return }
                submit("reset_friends", ["confirm": "reset"])
            }
            Button("Cancel", role: .cancel) {}
        } message: { Text(reset.object("confirm").text("body")) }
    }

    private func submit(_ intent: String, _ fields: JSON = [:], done: @escaping () -> Void = {}) {
        guard !busy, core.ready else { return }
        busy = true
        error = ""
        core.call(intent, fields, failure: {
            busy = false
            error = $0.text("message").nonempty ?? "Couldn’t link this device. Try again."
        }, done: { _ in
            busy = false
            done()
        })
    }
}
