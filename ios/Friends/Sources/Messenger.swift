import SwiftUI

@main
struct Messenger: App {
    @UIApplicationDelegateAdaptor(PrivacyDelegate.self) private var privacy

    var body: some Scene {
        WindowGroup { Root() }
        #if SZ_ADHOC
        .backgroundTask(.appRefresh(AppUpdates.refreshID)) {
            await AppUpdates.shared.refresh()
        }
        #endif
    }
}

#if SZ_ADHOC
/// A tap on “A new version is ready” leads straight to the question of iOS.
private struct WantedUpdate: ViewModifier {
    let active: Bool
    @ObservedObject private var updates = AppUpdates.shared
    @Environment(\.openURL) private var openURL

    func body(content: Content) -> some View {
        content.task(id: active && updates.wanted) {
            guard active, updates.wanted else { return }
            while updates.checking && !Task.isCancelled { try? await Task.sleep(for:.milliseconds(100)) }
            guard !Task.isCancelled else { return }
            await updates.install(openURL)
            updates.wanted = false
            if updates.unavailable { Friends.shared.notice = "The update isn’t ready to install yet. Try again later." }
        }
    }
}
#endif

/// The cover below hides everything while the app isn’t in front. `privacySensitive` must not be used for that, here or
/// in a sheet: it builds the content again each time, so an open chat came back empty and typed text was lost.
private struct Root: View {
    @Environment(\.scenePhase) private var phase
    @StateObject private var core = Friends.shared

    @State private var path: [ChatDestination] = []
    @State private var home = UUID()
    @State private var scanned: ScanTarget?
    @State private var target: ScanTarget?

    /// Runs once the scanner is gone: whatever was open closes, and a new chat list starts at what was scanned.
    private func openScanned() {
        guard let scanned = scanned ?? core.openedTarget else { return }
        self.scanned = nil
        core.openedTarget = nil
        path = []
        target = scanned
        home = UUID()
    }

    var body: some View {
        NavigationStack(path:$path) {
            ChatList(target:target,go:{ path.append($0) })
                .navigationDestination(for: ChatDestination.self) { place in
                    if place.info {
                        InfoPage(place,removed:{ path.removeAll { $0 == place || place.folder != nil && $0.folder == place.folder } }) {
                            let chat = ChatDestination(conversation:place.conversation)
                            // From somebody in Contacts the way back leads to the chats.
                            if path.contains(where:\.contacts) { path = [chat] } else { path.append(chat) }
                        }
                    } else if place.contacts {
                        Contacts { path.append($0) }
                    } else if place.archive {
                        ChatList(archive:true,leave:{ path.removeAll(where:\.archive) },go:{ path.append($0) })
                    } else if let folder = place.folder {
                        ChatList(folder:folder,leave:{ path.removeAll { $0.folder == folder } },go:{ path.append($0) })
                    } else {
                        Chat(id: place.conversation, initialMessage: place.message).id(place.conversation)
                    }
                }
        }
        .id(home)
        .modifier(AsksPrivacy(here:path.isEmpty && phase == .active))
        .coveredSheet(isPresented:$core.scanning,onDismiss:openScanned) {
            Scanner { scanned = $0; core.scanning = false }
        }
        .onChange(of:core.openedTarget) { _,next in if next != nil { openScanned() } }
        .onOpenURL { url in
            if url.scheme?.lowercased() == "szchat" { core.openedLink = OpenedLink(text:url.absoluteString) }
        }
        .environmentObject(core)
        .modifier(AppearanceModifier())
        .modifier(FeedbackCover())
        .onReceive(core.alertDestination) { destination in
            if destination.isEmpty || path.first?.conversation != destination || path.first?.info == true { core.path += 1 }
            path = destination.isEmpty ? [] : [ChatDestination(conversation: destination)]
        }
        .onChange(of:core.appLaunch) { _,app in if app != nil { path = [] } }
        .overlay {
            if phase != .active {
                Color(uiColor: .systemBackground).ignoresSafeArea()
                    .overlay(Image(systemName: "lock.fill").shown().font(.largeTitle).foregroundStyle(.secondary))
            }
        }
        .alert("SZ Chat", isPresented: Binding(get: { core.notice != nil }, set: { if !$0 { core.notice = nil } })) {
            Button("OK") { core.notice = nil }
        } message: { Text(core.notice ?? "") }
        #if SZ_ADHOC
        .modifier(WantedUpdate(active:phase == .active))
        #endif
        .modifier(OpensNeeded(active:phase == .active))
        .onChange(of:core.supportsCalls, initial:true) { _,_ in DirectCalls.shared.lifecycle(phase) }
        .onChange(of: phase, initial:true) { _, phase in
            DirectCalls.shared.lifecycle(phase)
            Feedback.shared.active(phase == .active)
            if phase == .active { Feedback.shared.attach() }
            core.sceneChanged(active: phase == .active)
            PushWake.shared.focus(phase == .active)
            if phase == .inactive { core.flush() }
            if phase == .active {
                AppUpdates.shared.check()
                #if SZ_ADHOC
                AppUpdates.shared.tidy()
                #endif
                FriendsNotifications.shared.report()
                PrivateNotifications.shared.deliver()
            }
        }
    }
}

private struct ChatRow: Identifiable {
    let id: String
    let data: JSON
    var time: Int { (data["timestamp_ms"] as? NSNumber)?.intValue ?? .max }
}

struct ChatList: View {
    private let go: (ChatDestination) -> Void
    /// Set where one folder's chats are shown on their own.
    private let currentFolder: String?
    private let showArchive: Bool
    private let leave: () -> Void
    @State private var creating = false
    @State private var adding: String?

    init(target: ScanTarget? = nil, folder: String? = nil, archive: Bool = false, leave: @escaping () -> Void = {}, go: @escaping (ChatDestination) -> Void) {
        self.go = go
        self.leave = leave
        currentFolder = folder
        showArchive = archive
        switch target {
        case .friend(let id): _adding = State(initialValue:id)
        case .app(let id): _appID = State(initialValue:id)
        case .channel(let id): _channel = State(initialValue:ChannelChat.ref(id))
        case nil: break
        }
    }

    private var allRows: [JSON] { (core.groupRows + core.chatRows + core.linkedRows).filter {
        // Somebody whose chat was deleted is still found, and stays while something is written to them.
        !$0.flag("chat_deleted") || !query.isEmpty || core.local.drafts[$0.text("conversation_id")] != nil
    } }
    @State private var appID: String?
    @State private var channel: String?
    private var activeApp: LinkedApp? { core.linkedApps.first(where: { $0.id == appID }) }
    /// The list of all chats, not one app's or one folder's.
    private var home: Bool { currentFolder == nil && activeApp == nil }
    /// A folder and the archive open like a chat, from the main list.
    private var inside: Bool { currentFolder != nil || showArchive }
    private var showTabs: Bool { !showArchive && currentFolder == nil && !core.linkedApps.isEmpty }

    private func openApp(_ id: String) {
        finishSelection()
        appID = id
    }
    @EnvironmentObject var core: Friends
    @State private var query = ""
    @State private var selecting = false
    @State private var selected: Set<String> = []
    @State private var editor: FolderEdit?
    @State private var folderPick: FolderPick?
    @State private var nextEditor: FolderEdit?
    @State private var folderChange: FolderChange?
    @State private var moving: ChatFolder?
    @State private var assistantChats: [String]?
    @State private var aboutLink: LinkedApp?
    @State private var manage = false
    @State private var deleting: ChatRow?
    @State private var leaving: ChatRow?
    private var chosen: ChatFolder? { core.folderBook?.folder(currentFolder) }
    @StateObject private var history = HistorySearchModel()
    @AppStorage(SortButton.key) private var unreadFirst = false
    /// Read since the list was last shown. They keep their place until it is shown again.
    @State private var held: Set<String> = []
    /// What the list showed when its order was last animated.
    @State private var place = ""
    @State private var shown = 0
    @Environment(\.scenePhase) private var phase
    @Environment(\.accessibilityReduceMotion) private var reduced

    /// Another list, not the same chats in another order.
    private var here: String { "\(appID ?? "")|\(query)|\(selecting)|\(unreadFirst)|\(core.chatsReady)" }

    private func waits(_ entry: Entry) -> Bool {
        switch entry {
        case .chat(let row): ChatSort.unread(row.data)
        case .folder(_,let chats): chats.contains(where:ChatSort.unread)
        }
    }

    /// Pinned chats, then those with something unread, then the rest; each part keeps the order by last message.
    private var sorted: [Entry] {
        let entries = entries
        guard unreadFirst, query.isEmpty else { return entries }
        var parts: [[Entry]] = [[],[],[]]
        for entry in entries { parts[core.local.pinned.contains(entry.id) || inFolder(entry) ? 0 : waits(entry) || held.contains(entry.id) ? 1 : 2].append(entry) }
        return parts.flatMap { $0 }
    }

    /// The folders in an open folder stay above its chats.
    private func inFolder(_ entry: Entry) -> Bool {
        if case .folder = entry { currentFolder != nil } else { false }
    }

    /// An app's unread chats can be older than those that are here.
    private var missesUnread: Bool {
        guard unreadFirst, let app = activeApp, core.moreChats else { return false }
        return app.unread > core.linkedRows.filter { LinkedChat.inApp($0.text("conversation_id"),app.id) }
            .reduce(0) { $0 + ($1["unread_count"] as? Int ?? 0) }
    }

    private var archivedCount: Int {
        allRows.filter { core.local.archived.contains($0.text("conversation_id")) }.count
    }

    /// Chats of a linked app are listed in its tab, in the folders they were added to, and wherever they are searched or archived.
    private func listed(_ id: String) -> Bool {
        if let app = activeApp { return LinkedChat.inApp(id,app.id) }
        if let folder = chosen { return (query.isEmpty ? folder.ids : folder.all).contains(id) }
        return !LinkedChat.isRef(id) || showArchive || !query.isEmpty
    }

    /// Chats in a folder are found there, and wherever chats are searched or archived.
    private var filed: Set<String> {
        guard !inside, query.isEmpty else { return [] }
        // A chat that is in a folder of Chats stays in its app's tab too: it isn't found inside that tab otherwise.
        if let app = activeApp { return core.topFolders(app.id).reduce(into:Set()) { $0.formUnion($1.all) } }
        return (core.folderBook?.folders ?? []).reduce(into:Set()) { $0.formUnion($1.ids) }
    }

    private enum Entry: Identifiable {
        case chat(ChatRow), folder(ChatFolder,[JSON])
        var id: String {
            switch self {
            case .chat(let row): row.id
            case .folder(let folder,_): "folder:" + folder.id
            }
        }
        var time: Int {
            switch self {
            case .chat(let row): FolderRow.time(row.data)
            case .folder(_,let chats): FolderRow.newest(chats).map(FolderRow.time) ?? 0
            }
        }
    }

    private var folders: [Entry] {
        guard !selecting, !showArchive, core.chatsReady, let book = core.folderBook else { return [] }
        let all = allRows.filter { !core.local.archived.contains($0.text("conversation_id")) }
        let within = currentFolder.map { book.within($0).subtracting([$0]) }
        let shown = query.isEmpty ? currentFolder == nil ? core.topFolders(activeApp?.id) : book.inside(currentFolder)
            : book.folders.filter {
                within?.contains($0.id) != false && $0.name.localizedCaseInsensitiveContains(query) && (activeApp == nil || core.tab(of:$0)?.id == activeApp?.id)
            }
        return shown.map { folder in .folder(folder,all.filter { folder.all.contains($0.text("conversation_id")) }) }
    }

    /// The main list: what is pinned, then friends in the library’s order, with groups and folders among them by time.
    private var entries: [Entry] {
        let chats = rows.map(Entry.chat)
        guard !inside, query.isEmpty else { return folders + chats }
        let folders = folders
        let pinned = chats.filter { core.local.pinned.contains($0.id) }
        let others = chats.filter { !core.local.pinned.contains($0.id) }
        if activeApp != nil {
            var timed = folders.filter { $0.time > 0 }[...], list = pinned
            timed.sort { $0.time > $1.time }
            for chat in others {
                while let next = timed.first, next.time > chat.time { list.append(next); timed.removeFirst() }
                list.append(chat)
            }
            return list + timed + folders.filter { $0.time == 0 }
        }
        var timed = (folders.filter { $0.time > 0 } + others.filter { GroupChat.rawID($0.id) != nil })
            .enumerated().sorted { $0.element.time == $1.element.time ? $0.offset < $1.offset : $0.element.time > $1.element.time }
            .map(\.element)[...]
        var list = pinned
        for chat in others where GroupChat.rawID(chat.id) == nil {
            while let next = timed.first, next.time > chat.time { list.append(next); timed.removeFirst() }
            list.append(chat)
        }
        return list + timed + folders.filter { $0.time == 0 }
    }

    private var rows: [ChatRow] {
        guard inside || core.chatsReady else { return [] }
        let filed = filed
        let visible = allRows.filter {
            // Somebody who wants to be friends waits for an answer in the main list.
            guard listed($0.text("conversation_id")),
                  !filed.contains($0.text("conversation_id")) || $0.text("request_direction") == "incoming" else { return false }
            return query.isEmpty || $0.text("title").localizedCaseInsensitiveContains(query) ||
                $0.text("subtitle").localizedCaseInsensitiveContains(query)
        }
        let byID = Dictionary(visible.map { ($0.text("conversation_id"), $0) }, uniquingKeysWith: { first, _ in first })
        let chats = core.local.ordered(visible.map { $0.text("conversation_id") }, archive: showArchive)
            .compactMap { id in byID[id].map { ChatRow(id: id, data: $0) } }
        // The library sorts friends only among themselves.
        guard inside || chats.contains(where:{ LinkedChat.isRef($0.id) }) else { return chats }
        return chats.filter { core.local.pinned.contains($0.id) } +
            chats.filter { !core.local.pinned.contains($0.id) }.sorted { $0.time > $1.time }
    }

    /// Chats of this folder that are not here yet.
    private var awaited: Bool {
        guard let folder = chosen else { return false }
        return core.moreChats && !folder.all.filter(LinkedChat.isRef).subtracting(core.linkedRows.map { $0.text("conversation_id") }).filter(core.shows).isEmpty
    }

    private func shownHit(_ id: String) -> Bool {
        activeApp.map { LinkedChat.inApp(id,$0.id) } ?? chosen.map { $0.all.contains(id) } ?? true
    }

    @ViewBuilder private func chatItem(_ entry: ChatRow) -> some View {
        if selecting {
            if entry.id != "you", !entry.id.hasPrefix("request:"), !entry.data.flag("blocked") {
                SelectableRow(id:entry.id,selected:$selected) { chatRow(entry,info:nil) }.listRowBackground(Color.clear)
            }
        } else { chatLink(entry) }
    }

    @ViewBuilder private var friendRows: some View {
            if !selecting && !showArchive && currentFolder == nil && query.isEmpty {
                let needs = core.needs.filter { activeApp == nil || $0.app == activeApp?.id }
                ForEach(needs) { NeedCard(need:$0) }
                if needs.isEmpty, let app = activeApp?.id, let link = core.link(app), link.kind != .needsYou { LinkLine(app:app) { aboutLink = activeApp } }
            }
            ForEach((selecting || !home || showArchive ? [] : core.list.rows("join_requests")).indices, id: \.self) { i in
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
            if !selecting && home && !showArchive && archivedCount > 0 {
                NavigationLink(value:ChatDestination(archive:true)) {
                    Label("Archived (\(archivedCount))",systemImage:"archivebox").shown().foregroundStyle(.tint)
                }.listRowBackground(Color.clear)
            }
            if query.isEmpty && !selecting && !showArchive && home { ConnectionRows() }
            if core.supportsPlugins && !selecting && !showArchive && home {
                AppDirectoryRows(query:query,manage:$manage)
            }
            ForEach(sorted) {
                switch $0 {
                case .folder(let folder,let chats): FolderRow(folder:folder,chats:chats,path:query.isEmpty ? "" : core.folderBook?.path(folder) ?? "",
                                                             move:core.nestsFolders ? { moving = folder } : nil) { go(ChatDestination(folder:folder.id,info:true)) }
                case .chat(let entry): chatItem(entry)
                }
            }
            if activeApp != nil && query.isEmpty && rows.isEmpty && (selecting || folders.isEmpty) && core.ready && core.chatsReady && !core.moreChats {
                Words("No conversations yet").foregroundStyle(.secondary).listRowBackground(Color.clear)
            }
            if core.moreChats && !showArchive && (activeApp != nil || awaited) { MoreChats() }
            if !selecting, !query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty, core.ready {
                Section(words:"Messages") {
                    HistoryResults(model: history, archivedOnly: showArchive, includes: shownHit)
                }
            }
    }

    /// The list itself, in its order.
    private var chats: some View {
        let sorted = sorted
        let order = sorted.map(\.id)
        let waiting = Set(sorted.filter(waits).map(\.id))
        let more = missesUnread ? core.linkedRows.count : -1
        return List {
            friendRows
            // Room for the button under the last chat.
            if offersAssistant { Color.clear.frame(height:52).listRowBackground(Color.clear).listRowSeparator(.hidden).accessibilityHidden(true) }
        }
            .animation(reduced || place != here ? nil : .snappy(duration:0.35),value:order)
            // Another order starts at the top.
            .id(unreadFirst)
            .onChange(of:waiting,initial:true) { _,now in held.formUnion(now) }
            .onChange(of:here,initial:true) { _,now in
                // Once this list is there, so that it doesn’t slide in.
                DispatchQueue.main.async { place = now }
                shown += 1
            }
            .onAppear { shown += 1 }
            .onChange(of:phase) { _,now in if now == .active { shown += 1 } }
            .task(id:shown) {
                try? await Task.sleep(for:.milliseconds(500))
                if !Task.isCancelled { held = Set(self.sorted.filter(waits).map(\.id)) }
            }
            .onChange(of:more,initial:true) { _,_ in if missesUnread { core.loadMoreChats() } }
    }

    var body: some View {
        chats
        .modifier(SortWords())
        .task(id: selecting ? "" : query) { await history.update(selecting ? "" : query, in: nil, core: core) }
        .safeAreaInset(edge:.top, spacing:0) {
            if showTabs && !selecting {
                AppTabs(apps:core.linkedApps,appID:$appID,about:$aboutLink)
            }
        }
        .onChange(of:core.appLaunch,initial:true) { _,id in
            guard let id, !inside else { return }
            openApp(id)
            core.appLaunch = nil
        }
        .onChange(of:core.apps) { _,_ in
            if activeApp == nil { appID = nil }
            selected.subtract(core.carrierIDs)
            selected = selected.filter(core.shows)
        }
        .safeAreaInset(edge:.bottom) {
            if selecting { selectionBar }
        }
        .overlay(alignment:.bottomTrailing) { if offersAssistant { assistantButton } }
        .modifier(FolderNote(change:$folderChange))
        // The bar for the selected chats is in the same place.
        .onChange(of:selecting) { _,on in if on { folderChange = nil } }
        .onChange(of:core.folderBook) { _,next in
            if currentFolder != nil && next?.folder(currentFolder) == nil { leave() }
        }
        .onChange(of:core.folderAccount) { _,_ in
            finishSelection()
            if inside { leave() }
            appID = nil
            assistantChats = nil
        }
        .onChange(of:archivedCount) { _,count in if showArchive && count == 0 && core.ready { leave() } }
        .onChange(of: core.ready) { _, ready in if !ready { query = "" } }
        .listStyle(.plain)
        .scrollContentBackground(.hidden)
        .background(Wallpaper(chat: false).ignoresSafeArea())
        .overlay {
            if !core.ready || (!inside && !core.chatsReady) { ProgressView().accessibilityLabel("Starting SZ Chat") }
            else if let folder = chosen, rows.isEmpty && folders.isEmpty && query.isEmpty && !showArchive && !selecting && !awaited {
                ContentUnavailableView {
                    Label("No chats here",systemImage:"folder").shown()
                } actions: {
                    Button(words:"Edit folder") { go(ChatDestination(folder:folder.id,info:true)) }
                }
            } else if (core.appsReady && core.apps.isEmpty) && home && !selecting && rows.isEmpty && folders.isEmpty && archivedCount == 0 && !showArchive && core.openConnections.isEmpty && core.list.rows("join_requests").isEmpty {
                if query.isEmpty {
                    ContentUnavailableView {
                        Label("Start a conversation", systemImage: "bubble.left.and.bubble.right").shown()
                    } description: {
                        Words("Add a friend by ID or find someone nearby.")
                    } actions: {
                        NavigationLink(words:"Add a friend") { AddFriend() }.buttonStyle(.borderedProminent)
                        NavigationLink(words:"Use an existing profile") { Join() }
                    }
                }
            }
        }
        .alert(deleting.map(deletion) ?? "",isPresented:Binding(
            get:{ deleting != nil },set:{ if !$0 { deleting = nil } }),presenting:deleting) { entry in
            Button("Delete",role:.destructive) {
                core.call("delete_history",["conversation_id":entry.id],showResultMessage:false,failure:{ error in
                    core.notice = (["not_allowed","stale","group_needs_update"].contains(error.text("code")) ? error.text("message").nonempty : nil)
                        ?? "Couldn’t delete this chat. Try again."
                }) { _ in
                    core.edit { $0.forget(entry.id) }
                    PastedPicture.forget(entry.id,account:core.folderAccount)
                    VoiceTake.forget(entry.id,account:core.folderAccount)
                }
            }
            Button("Cancel",role:.cancel) {}
        } message: { Text(deletionNote($0)) }
        .navigationDestination(item:$adding) { AddFriend(id:$0) }
        .navigationDestination(item:$channel) { Chat(id:$0) }
        .modifier(LeaveChannel(id:leaving?.id ?? "",name:leaving?.data.text("title") ?? "",asking:Binding(get:{ leaving != nil },set:{ if !$0 { leaving = nil } })))
        .coveredSheet(isPresented:$creating) { NewGroup { go(ChatDestination(conversation:$0)) } }
        // At the top: from the bottom it would slide over the message field of a chat being opened.
        .searchable(text: $query, placement: .navigationBarDrawer(displayMode: .always))
        .coveredSheet(item:$editor) { FolderEditor(edit:$0) }
        .coveredSheet(item:$moving) { FolderMover(folder:$0) { folderChange = $0 } }
        .coveredSheet(item:$folderPick,onDismiss:{ editor = nextEditor; nextEditor = nil }) { pick in
            FolderSheet(chats:pick.chats,title:pick.title) { folderChange = $0; finishSelection() } create: {
                nextEditor = FolderEdit(book:core.folderBook ?? pick.book,selected:pick.chats,app:activeApp)
                folderPick = nil
            }
        }
        .navigationDestination(isPresented:$manage) { FolderManager() }
        .navigationDestination(item:$assistantChats) { AssistantChat(session:core.assistant,selected:Set($0),writing:$0.isEmpty) }
        .navigationBarTitleDisplayMode(showTabs || inside ? .inline : .large)
        .screen("Chats",title:selecting ? "\(selected.count) selected" : showArchive ? "Archived" : chosen?.name ?? ScreenCover.own("Chats"))
        .scanButton()
        .toolbar {
            ToolbarItemGroup(placement:.topBarLeading) {
                if selecting { Button(words:"Cancel") { finishSelection() } }
                else if !inside {
                    NavigationLink { Profile() } label: { Label("Settings",systemImage:"gearshape").shown() }
                    if core.supportsFolders {
                        Menu {
                            if activeApp == nil || core.supportsLinkedChats {
                                Button { selecting = true } label: { Label("Select chats",systemImage:"checkmark.circle").shown() }
                                    .disabled(rows.isEmpty)
                            }
                            if let app = activeApp, core.supportsLinkedChats, let book = core.folderBook {
                                Button { editor = FolderEdit(book:book,app:app) } label: { Label("New folder",systemImage:"folder.badge.plus").shown() }
                            }
                            Button { manage = true } label: { Label("Chat folders",systemImage:"folder").shown() }
                        } label: { Words("Edit") }
                    }
                }
            }
            ToolbarItemGroup(placement:.topBarTrailing) {
                if selecting {
                    Button(words:"Select shown") {
                        selected.formUnion(rows.filter { $0.id != "you" && !$0.id.hasPrefix("request:") && !$0.data.flag("blocked") }.map(\.id))
                    }
                } else if showArchive {
                    SortButton()
                    if core.supportsFolders {
                        Menu {
                            Button { selecting = true } label: { Label("Select chats",systemImage:"checkmark.circle").shown() }
                        } label: { Words("Edit") }
                    }
                } else if let folder = chosen {
                    SortButton()
                    Menu {
                        Button { selecting = true } label: { Label("Select chats",systemImage:"checkmark.circle").shown() }
                        if core.nestsFolders, let book = core.folderBook {
                            Button { editor = FolderEdit(book:book,parent:folder.id) } label: { Label("New folder",systemImage:"folder.badge.plus").shown() }
                            Button { moving = folder } label: { Label("Move to folder",systemImage:"folder.badge.gearshape").shown() }
                        }
                        Button { go(ChatDestination(folder:folder.id,info:true)) } label: { Label("Edit folder",systemImage:"folder").shown() }
                    } label: { Words("Edit") }
                } else {
                    SortButton()
                    if core.supportsGroups {
                        Menu {
                            Button { go(ChatDestination(contacts:true)) } label: { Label("Contacts",systemImage:"person.crop.circle").shown() }
                            Button { adding = "" } label: { Label("Add friends",systemImage:"person.badge.plus").shown() }
                            Button { creating = true } label: { Label("New group",systemImage:"person.3").shown() }
                        } label: { Label("New chat",systemImage:"square.and.pencil").shown() }
                    } else {
                        NavigationLink { AddFriend() } label: { Label("Add friends",systemImage:"person.badge.plus").shown() }
                    }
                }
            }
        }
    }

    private func deletion(_ entry: ChatRow) -> String {
        let name = entry.data.text("title")
        if GroupChat.rawID(entry.id) != nil || entry.data.flag("group") { return "Delete the chat “\(name)”?" }
        return "Delete your chat with \(name)?"
    }

    private func deletionNote(_ entry: ChatRow) -> String {
        if LinkedChat.isRef(entry.id) {
            return core.deletesChats ? "The messages are deleted on your devices. The others keep their copies.\n\nIt comes back when somebody writes."
                : "The messages are deleted on this device. It stays in \(entry.data.object("app").text("name")) and comes back here when somebody writes."
        }
        if GroupChat.rawID(entry.id) != nil {
            let member = core.deletesChats && entry.data.text("group_state") == "active"
            return "The messages are deleted on your devices. The others keep their copies." +
                (member ? "\n\nYou stay in the group, and the chat comes back when somebody writes." : "")
        }
        let name = entry.data.text("title")
        return "The messages are deleted on your devices. \(name) keeps their copy, and anything you sent that is still waiting to go won’t be sent.\n\n\(name) stays in your contacts."
    }

    private func finishSelection() {
        selecting = false
        selected.removeAll()
        query = ""
    }

    private var offersAssistant: Bool { core.ready && core.supportsFolders && !selecting && !inside }

    private var assistantButton: some View {
        Button { assistantChats = [] } label: {
            Image(systemName:"sparkles").shown().font(.system(size:20,weight:.semibold)).foregroundStyle(.tint)
                .frame(width:44,height:44)
                .background(Color(uiColor:.secondarySystemGroupedBackground),in:Circle())
                .shadow(color:.black.opacity(0.18),radius:6,y:2)
                .contentShape(Circle())
        }.buttonStyle(.plain).accessibilityLabel("Assistant").padding(16)
    }

    private var selectionBar: some View {
        HStack {
            if let book = core.folderBook {
                addToFolder(book,selected)
            }
            Spacer()
            if activeApp == nil && !selected.contains(where:LinkedChat.outside) {
                Button {
                    assistantChats = selected.sorted()
                    finishSelection()
                } label: { Label("Assistant",systemImage:"sparkles").shown() }
                    .disabled(!selected.isSubset(of:Set(core.agentChoices.map(\.id))))
            }
        }.disabled(selected.isEmpty || core.editingFolders).padding().background(.bar)
    }

    private func addToFolder(_ book: FolderBook, _ ids: Set<String>) -> some View {
        Button {
            let one = ids.count == 1 ? allRows.first(where:{ $0.text("conversation_id") == ids.first })?.text("title").nonempty : nil
            folderPick = FolderPick(book:book,chats:ids,title:one ?? (ids.count == 1 ? "1 chat" : "\(ids.count) chats"))
        } label: { Label("Add to folder",systemImage:"folder.badge.plus").shown() }
    }

    @ViewBuilder private func folderOptions(_ id: String) -> some View {
        if core.supportsFolders {
            Button { selected = [id]; selecting = true } label: { Label("Select chats",systemImage:"checkmark.circle").shown() }
            if let book = core.folderBook {
                addToFolder(book,[id])
                removeButton(id)
            }
        }
    }

    @ViewBuilder private func removeButton(_ id: String) -> some View {
        if let book = core.folderBook, let folder = chosen, folder.ids.contains(id) {
            Button {
                core.updateFolders(book, actions:[["op":"remove","folder_id":folder.id,"chat_ids":[id]]]) { error in
                    if let error { core.notice = error }
                }
            } label: { Label("Remove from folder",systemImage:"folder.badge.minus").shown() }
        }
    }

    @ViewBuilder private func chatOptions(_ entry: ChatRow) -> some View {
        let id = entry.id
        if (entry.data["unread_count"] as? Int ?? 0) > 0 {
            Button { core.call("mark_read",["conversation_id":id]) } label: { Label("Mark as read",systemImage:"checkmark.message").shown() }
        }
        muteButton(entry)
        if LinkedChat.isRef(id) {
            Button(role:.destructive) { deleting = entry } label: { Label("Delete chat",systemImage:"trash").shown() }
        } else if ChannelChat.isRef(id) {
            Button(role:.destructive) { leaving = entry } label: { Label("Remove from chats",systemImage:"minus.circle").shown() }
        } else if core.deletesChats && id != "you" && !id.hasPrefix("request:") && !entry.data.flag("blocked") && entry.data.object("waiting").isEmpty {
            Button(role:.destructive) { deleting = entry } label: { Label("Delete chat",systemImage:"trash").shown() }
        }
    }

    @ViewBuilder private func groupOptions(_ entry: ChatRow) -> some View {
        if core.mutesGroups { muteButton(entry) }
        if (entry.data["features"] as? [String] ?? []).contains("delete") {
            Button(role:.destructive) { deleting = entry } label: { Label("Delete chat",systemImage:"trash").shown() }
        }
    }

    private func muteButton(_ entry: ChatRow) -> some View {
        let id = entry.id
        let muted = entry.data.flag("muted")
        return Button { core.mute(id,!muted) } label: {
            Label(muted ? "Unmute" : "Mute",systemImage:muted ? "bell" : "bell.slash").shown()
        }
    }

    private func chatRow(_ entry: ChatRow, info: (() -> Void)?) -> some View {
        let row = entry.data
        let pinned = core.local.pinned.contains(entry.id)
        let draft = core.local.drafts[entry.id]
        return HStack(spacing: 12) {
            RowPicture(open:info) {
                Avatar(row: row, marked: activeApp == nil && chosen.flatMap(core.tab) == nil)
            }
            VStack(alignment: .leading, spacing: 4) {
                HStack {
                    Text(row.text("title")).font(.headline).lineLimit(1)
                    if row.flag("muted") {
                        Image(systemName:"bell.slash.fill").shown().font(.caption).foregroundStyle(.secondary).accessibilityLabel("Muted")
                    }
                    Spacer()
                    if pinned { Image(systemName: "pin.fill").shown().font(.caption).foregroundStyle(.secondary).accessibilityLabel("Pinned") }
                    Text(row.text("time_label")).shown().font(.caption).foregroundStyle(.secondary)
                }
                HStack {
                    if let draft {
                        Text(verbatim: "Draft · " + (draft.body.isEmpty ? draft.quote : draft.body))
                            .foregroundStyle(.orange).lineLimit(2).font(.subheadline)
                    } else if !row.object("presence").text("typing").isEmpty {
                        let now = row.object("presence")
                        Text(verbatim:now.text("short").nonempty ?? now.text("label")).foregroundStyle(.tint).lineLimit(1).font(.subheadline)
                    } else {
                        Text(row.text("subtitle")).foregroundStyle(.secondary).lineLimit(2).font(.subheadline)
                    }
                    Spacer()
                    RouteBadge(row.object("route"))
                    if row.flag("mentioned") {
                        Image(systemName:"at").shown().font(.subheadline.bold()).foregroundStyle(.tint).accessibilityLabel("You were mentioned")
                    }
                    if let unread = row["unread_count"] as? Int, unread > 0 {
                        UnreadBadge(count:unread,quiet:row.flag("muted"))
                    } else if row.flag("unread") {
                        Circle().fill(.tint).frame(width: 10, height: 10).accessibilityLabel("Unread")
                    }
                }
            }
        }
    }

    private func chatLink(_ entry: ChatRow) -> some View {
        let pinned = core.local.pinned.contains(entry.id)
        let info = InfoPage.has(entry.data) ? { go(ChatDestination(conversation:entry.id,info:true)) } : nil
        return NavigationLink(value: ChatDestination(conversation:entry.id)) { chatRow(entry,info:info) }
            .rowPage(ChannelChat.isRef(entry.id) ? "Channel info" : GroupChat.rawID(entry.id) != nil || entry.data.flag("group") ? "Group info" : "Contact info",info)
            .contextMenu {
                if entry.id != "you", !entry.id.hasPrefix("request:"), !entry.data.flag("blocked") { folderOptions(entry.id) }
                if LinkedChat.quiets(entry.data) { chatOptions(entry) }
                else if GroupChat.rawID(entry.id) != nil { groupOptions(entry) }
            }
            .listRowBackground(Color.clear)
            .swipeActions(edge: .leading) {
                Button {
                    core.edit { $0.togglePin(entry.id) }
                } label: {
                    Label(pinned ? "Unpin" : "Pin", systemImage: pinned ? "pin.slash" : "pin")
                }.tint(.orange)
            }
            .swipeActions(edge: .trailing) {
                Button {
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
            Section {
                Button {
                    account = id
                    name = displayName
                    editing = true
                } label: {
                    LabeledContent("Display name", value: displayName.isEmpty ? "Set name" : displayName)
                }.foregroundStyle(.primary).disabled(saving || id.isEmpty)
                if !core.ownID.isEmpty {
                    LabeledContent("Friends ID", value: core.ownID)
                    NavigationLink { MyFriendsQR() } label: { Label("My QR code", systemImage: "qrcode").shown() }
                }
            } header: { Words("Your profile") } footer: { FriendsIDNote() }
            Section {
                NavigationLink { LinkedDevices() } label: { Label("Devices", systemImage: "iphone.and.arrow.forward").shown() }
                if core.supportsFolders {
                    NavigationLink { FolderManager() } label: { Label("Chat folders",systemImage:"folder").shown() }
                    NavigationLink { AssistantChat(session:core.assistant) } label: { Label("Assistant chat",systemImage:"sparkles").shown() }
                }
                NavigationLink { AppearancePane() } label: { Label("Appearance", systemImage: "paintpalette.fill").shown() }
                AppUpdateRow()
                if core.supportsTranslation {
                    NavigationLink { TranslationSettings() } label: { Label("Translation", systemImage: "character.bubble").shown() }
                }
                NavigationLink { NotificationsSettings() } label: { Label("Notifications and sounds", systemImage: "bell.badge").shown() }
                if let label = core.settings.object("privacy").text("label").nonempty {
                    NavigationLink { FriendsPrivacy() } label: { Label { Text(verbatim:label).shown() } icon: { Image(systemName:"eye").shown() } }
                }
                if let label = core.settings.object("auto_files").text("label").nonempty {
                    NavigationLink { ArrivingFiles() } label: { Label { Text(verbatim:label) } icon: { Image(systemName:"photo.badge.arrow.down").shown() } }
                }
                if core.supportsMesh, !core.settings.object("mesh").isEmpty {
                    NavigationLink { RelaySettings() } label: {
                        Label("Bluetooth relays", systemImage: "antenna.radiowaves.left.and.right").shown()
                    }
                }
            }
            if core.supportsMesh, core.settings.object("mesh")["debug"] != nil {
                Section {
                    Toggle(isOn: Binding(get: { core.settings.object("mesh").flag("debug") },
                                         set: { core.setRelay("debug", $0) })) {
                        Label("Debug mode", systemImage: "ladybug").shown()
                    }.disabled(core.savingRelay)
                } footer: {
                    Words("Show a privacy note in message info.")
                }
            }
            ProfileLinks()
            if core.supportsFeedback { FeedbackSettings() }
        }
        .screen("Settings")
        .scanButton()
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
                Section(words:"Existing profile") {
                    TextField("Friends ID", text: $id).autocorrectionDisabled().textInputAutocapitalization(.never)
                    FriendsIDScanControls(id: $id)
                    Button(words:"Continue") { submit("join_profile", ["friends_id": FriendsID.typed(id)]) }
                        .disabled(FriendsID.typed(id).isEmpty)
                }
            } else if reset.text("action") == "reset_friends", !reset.object("confirm").isEmpty {
                Button(reset.text("label"), role: .destructive) { confirmingReset = true }
            }
            if !data.object("code_field").isEmpty {
                Section {
                    TextField("8-digit code", text: $code).keyboardType(.numberPad)
                        .onChange(of: code) { code = String(code.filter { "0123456789".contains($0) }.prefix(8)) }
                    Button(words:"Join") { submit("enter_join_code", ["code": code]) }
                        .disabled(!data.object("code_field").flag("enabled") || code.count != 8)
                } header: { Words("Approval code") } footer: {
                    if let hint = data.text("hint").nonempty { Text(hint) }
                }
            }
            if data.rows("actions").contains(where: { $0.text("action") == "cancel_join" }) {
                Button(words:"Cancel linking", role: .cancel) { submit("cancel_join") { dismiss() } }
            }
            if data.text("state") == "joined" { Button(words:"Done") { dismiss() } }
            if !error.isEmpty { Text(error).foregroundStyle(.red) }
        }
        .disabled(!core.ready || busy)
        .screen("Link a device")
        .scanButton()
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
