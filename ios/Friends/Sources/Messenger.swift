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
    @ObservedObject private var lock = AppLock.shared
    /// In front and not locked. What is under the lock counts as not on the screen.
    private var seen: Bool { phase == .active && !lock.locked }
    @ObservedObject private var permissions = Permissions.shared
    /// A question of iOS takes the front away from the app, but the person still looks at it.
    private var asked: Bool { permissions.asking && phase == .inactive && !lock.locked }

    @ObservedObject private var tabs = MainTabs.shared
    @State private var path: [ChatDestination] = []
    @State private var home = UUID()
    @State private var scanned: ScanTarget?
    @State private var target: ScanTarget?
    /// The chats are here, or it takes so long that it must show. Until then nothing half built is seen.
    @State private var opened = false
    @State private var questioning = false

    /// Runs once the scanner is gone: whatever was open closes, and a new chat list starts at what was scanned.
    private func openScanned() {
        guard let scanned = scanned ?? core.openedTarget else { return }
        self.scanned = nil
        core.openedTarget = nil
        if case .chat(let id) = scanned { core.alertDestination.send(id); return }
        path = []
        tabs.showChats()
        target = scanned
        home = UUID()
    }

    @ViewBuilder private func page(_ place: ChatDestination, _ path: Binding<[ChatDestination]>) -> some View {
        let go = { (next: ChatDestination) in path.wrappedValue.append(next) }
        if place.info {
            InfoPage(place,removed:{ path.wrappedValue.removeAll { $0 == place || place.folder != nil && $0.folder == place.folder } }) {
                go(ChatDestination(conversation:place.conversation))
            }
        } else if place.calls {
            CallList(go:go)
        } else if place.archive {
            ChatList(archive:true,leave:{ path.wrappedValue.removeAll(where:\.archive) },go:go)
        } else if let folder = place.folder {
            ChatList(folder:folder,leave:{ path.wrappedValue.removeAll { $0.folder == folder } },go:go)
        } else {
            Chat(id:place.conversation,initialMessage:place.message).id(place.conversation)
        }
    }

    var body: some View {
        ZStack {
            NavigationStack(path:$path) {
                ChatList(target:target,go:{ path.append($0) })
                    .navigationDestination(for:ChatDestination.self) { page($0,$path) }
            }
            .id(home)
            .mainPage(.chats,tabs.tab)
            if tabs.built.contains(.contacts) {
                NavigationStack(path:$tabs.contacts) {
                    Contacts(shown:tabs.tab == .contacts) { tabs.contacts.append($0) }
                        .safeAreaInset(edge:.bottom,spacing:0) { MainBar() }
                        .navigationDestination(for:ChatDestination.self) { page($0,$tabs.contacts) }
                }.mainPage(.contacts,tabs.tab)
            }
            if tabs.built.contains(.settings) {
                NavigationStack { Profile().safeAreaInset(edge:.bottom,spacing:0) { MainBar() } }.mainPage(.settings,tabs.tab)
            }
            if tabs.built.contains(.profile) {
                NavigationStack { OwnProfile().safeAreaInset(edge:.bottom,spacing:0) { MainBar() } }.mainPage(.profile,tabs.tab)
            }
        }
        .modifier(AsksPrivacy(here:tabs.tab == .chats && path.isEmpty && seen,open:$questioning))
        .modifier(AsksPermissions(here:tabs.tab == .chats && path.isEmpty && seen && opened,active:phase == .active))
        .coveredSheet(isPresented:$core.scanning,onDismiss:openScanned) {
            Scanner(app:core.scanningApp) { scanned = $0; core.scanning = false }
        }
        .coveredSheet(item:$core.bringing) { OlderPage(start:$0) }
        .onChange(of:core.openedTarget) { _,next in if next != nil { openScanned() } }
        .onOpenURL { url in
            if url.scheme?.lowercased() == "szchat" { core.openedLink = OpenedLink(text:url.absoluteString) }
        }
        .environment(\.scenePhase,lock.locked ? .inactive : phase)
        .environmentObject(core)
        .modifier(AppearanceModifier())
        .modifier(FeedbackCover())
        .onReceive(core.alertDestination) { destination in
            if destination.isEmpty || path.first?.conversation != destination || path.first?.info == true { core.path += 1 }
            path = destination.isEmpty ? [] : [ChatDestination(conversation: destination)]
            tabs.showChats()
        }
        .onReceive(core.showInChat) { place in
            // A chat that is open below its page does it itself.
            if (tabs.tab == .contacts ? tabs.contacts : path).contains(where:{ $0.conversation == place.conversation && !$0.info }) { return }
            path = [place]
            tabs.showChats()
        }
        .onChange(of:core.appLaunch) { _,app in if app != nil { path = []; tabs.showChats() } }
        .overlay {
            if !seen && !asked || !opened {
                Color(uiColor: .systemBackground).ignoresSafeArea()
                    .overlay(Image(systemName: "lock.fill").shown().font(.largeTitle).foregroundStyle(.secondary).opacity(opened ? 1 : 0))
            }
        }
        .onChange(of:core.ready && core.chatsReady, initial:true) { _,here in if here { opened = true; core.warmRows(core.list.rows("rows")) } }
        .task {
            try? await Task.sleep(for:.seconds(2.5))
            opened = true
        }
        .alert("SZ Chat", isPresented: Binding(get: { core.notice != nil && !questioning }, set: { if !$0 { core.notice = nil } })) {
            Button("OK") { core.notice = nil }
        } message: { Text(core.notice ?? "") }
        #if SZ_ADHOC
        .modifier(WantedUpdate(active:seen))
        #endif
        .modifier(OpensNeeded(active:seen))
        .onChange(of:core.supportsCalls, initial:true) { _,_ in DirectCalls.shared.lifecycle(phase) }
        .onChange(of:lock.locked) { _,_ in core.sceneChanged(active: seen) }
        .onChange(of: phase, initial:true) { _, phase in
            DirectCalls.shared.lifecycle(phase)
            Feedback.shared.active(phase == .active)
            if phase == .active { Feedback.shared.attach() }
            core.sceneChanged(active: seen)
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
        case .chat, nil: break
        }
    }

    private var allRows: [JSON] {
        let marked = core.local.unread ?? []
        return (core.groupRows + core.chatRows + core.linkedRows).compactMap { row in
            let id = row.text("conversation_id")
            // Somebody whose chat was deleted is still found, and stays while something is written to them.
            guard !row.flag("chat_deleted") || !query.isEmpty || core.local.drafts[id] != nil else { return nil }
            guard marked.contains(id) else { return row }
            var row = row
            row["unread"] = true
            return row
        }
    }
    @State private var appID: String?
    @State private var channel: String?
    /// While the lists are swiped, a copy of this view draws the one beside. Its tab, if it isn’t the chosen one.
    private var beside: String??
    private var activeApp: LinkedApp? {
        let id = beside ?? appID
        return core.linkedApps.first(where: { $0.id == id })
    }
    /// The list that comes into view while swiping: 1 is the next tab, -1 the one before.
    @State private var toward = 0
    @State private var shift: CGFloat = 0
    @State private var width: CGFloat = 0
    /// The list of all chats, not one app's or one folder's.
    private var home: Bool { currentFolder == nil && activeApp == nil }
    /// A folder and the archive open like a chat, from the main list.
    private var inside: Bool { currentFolder != nil || showArchive }
    private var showTabs: Bool { !showArchive && currentFolder == nil && !core.linkedApps.isEmpty }

    private func openApp(_ id: String) {
        finishSelection()
        toward = 0
        shift = 0
        appID = id
    }
    @EnvironmentObject var core: Friends
    @State private var query = ""
    @State private var selecting = false
    @State private var selected: Set<String> = []
    @State private var editor: FolderEdit?
    @State private var folderPick: FolderPick?
    @State private var nextEditor: FolderEdit?
    @State private var moving: FolderMove?
    @State private var deed: FolderDeed?
    @State private var deletingFolders = [ChatFolder]()
    @State private var muting: Set<String>?
    @State private var assistantChats: [String]?
    @State private var aboutLink: LinkedApp?
    /// The apps whose connection is being checked for longer than a moment. A line that comes and goes would move the chats.
    @State private var slowLinks = Set<String>()
    @State private var manage = false
    @State private var linking = false
    @State private var deleting = [JSON]()
    @State private var leaving: ChatRow?
    private var chosen: ChatFolder? { core.folderBook?.folder(currentFolder) }
    @StateObject private var history = HistorySearchModel()
    @AppStorage(SortButton.key) private var unreadFirst = false
    @ObservedObject private var permissions = Permissions.shared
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
        var parts: [[Entry]] = [[],[],[],[]]
        for entry in entries {
            parts[inFolder(entry) ? 0 : core.local.pinned.contains(entry.id) ? 1 : waits(entry) || held.contains(entry.id) ? 2 : 3].append(entry)
        }
        parts[1].sort { $0.time > $1.time }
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
    private func listed(_ id: String, _ foldered: Set<String>) -> Bool {
        if let app = activeApp { return LinkedChat.inApp(id,app.id) || foldered.contains(id) }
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
        guard !selecting || query.isEmpty, !showArchive, core.chatsReady, let book = core.folderBook else { return [] }
        let all = allRows.filter { !core.local.archived.contains($0.text("conversation_id")) }
        let within = currentFolder.map { book.within($0).subtracting([$0]) }
        let shown = query.isEmpty ? currentFolder == nil ? core.topFolders(activeApp?.id) : book.inside(currentFolder)
            : book.folders.filter {
                within?.contains($0.id) != false && PickMatch.matches(query,$0.name) && (activeApp == nil || core.tab(of:$0)?.id == activeApp?.id)
            }
        return shown.map { folder in .folder(folder,all.filter { folder.all.contains($0.text("conversation_id")) }) }
    }

    /// The main list: what is pinned, then friends in the library’s order, with groups and folders among them by time.
    private var entries: [Entry] {
        let chats = rows.map(Entry.chat)
        let pins = core.local.pinned
        func arranged(_ entries: [Entry]) -> [Entry] {
            let byID = Dictionary(entries.map { ($0.id,$0) }) { first,_ in first }
            return core.local.arranged(entries.map(\.id).filter(pins.contains)).compactMap { byID[$0] }
        }
        guard !inside, query.isEmpty else {
            guard currentFolder != nil, query.isEmpty else { return folders + chats }
            let folders = folders
            return arranged(folders) + folders.filter { !pins.contains($0.id) } + chats
        }
        let every = folders
        let pinned = arranged(every + chats)
        let folders = every.filter { !pins.contains($0.id) }
        let others = chats.filter { !pins.contains($0.id) }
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
        let filed = filed, foldered = foldered
        let visible = allRows.filter {
            // Somebody who wants to be friends waits for an answer in the main list.
            guard listed($0.text("conversation_id"),foldered),
                  !filed.contains($0.text("conversation_id")) || $0.text("request_direction") == "incoming" else { return false }
            return query.isEmpty || PickMatch.matches(query,$0.text("title")) ||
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

    /// While an app’s tab is searched: what is in its folders. Other chats can be there too.
    private var foldered: Set<String> {
        guard core.placesFolders, !query.isEmpty, let app = activeApp else { return [] }
        return core.topFolders(app.id).reduce(into:Set()) { $0.formUnion($1.all) }
    }

    private func shownHit(_ id: String, _ foldered: Set<String>) -> Bool {
        activeApp.map { LinkedChat.inApp(id,$0.id) || foldered.contains(id) } ?? chosen.map { $0.all.contains(id) } ?? true
    }

    private func movePins(_ from: IndexSet, _ to: Int) {
        var ids = sorted.map(\.id)
        ids.move(fromOffsets:from,toOffset:to)
        core.edit { $0.movePins(ids.filter($0.pinned.contains)) }
    }

    @ViewBuilder private func folderItem(_ entry: Entry, _ folder: ChatFolder, _ chats: [JSON]) -> some View {
        let pinned = core.local.pinned.contains(entry.id)
        if selecting {
            SelectableRow(id:entry.id,selected:$selected) { FolderRow(folder:folder,chats:chats,pinned:pinned) }.chatLine(pinned:pinned)
        } else {
            FolderRow(folder:folder,chats:chats,path:query.isEmpty ? "" : core.folderBook?.path(folder) ?? "",pinned:pinned) { go(ChatDestination(folder:folder.id,info:true)) }
                .contextMenu { folderMenu(folder,pinned) }
                .swipeActions(edge:.leading) { pinButton([entry.id],pinned).tint(.orange) }
        }
    }

    @ViewBuilder private func folderMenu(_ folder: ChatFolder, _ pinned: Bool) -> some View {
        pinButton(["folder:" + folder.id],pinned)
        Button { deed = .rename(folder) } label: { Label("Rename",systemImage:"pencil").shown() }
        if core.sharesFolders { Button { deed = .picture(folder) } label: { Label("Change picture",systemImage:"photo").shown() } }
        if core.nestsFolders { Button { moving = FolderMove(folders:[folder]) } label: { Label("Move to folder",systemImage:"folder.badge.gearshape").shown() } }
        muteButton(folder)
        Button { go(ChatDestination(folder:folder.id,info:true)) } label: { Label("Edit folder",systemImage:"folder").shown() }
        if query.isEmpty { Button { selected = ["folder:" + folder.id]; selecting = true } label: { Label("Select",systemImage:"checkmark.circle").shown() } }
        Button(role:.destructive) { deletingFolders = [folder] } label: { Label("Delete folder",systemImage:"trash").shown() }
    }

    private func muteButton(_ folder: ChatFolder, done: @escaping () -> Void = {}) -> some View {
        FolderMuteButton(folder:folder,ask:{ deed = .mute(folder) },open:{ go(ChatDestination(folder:$0,info:true)) },done:done)
    }

    private func pinButton(_ ids: [String], _ pinned: Bool, done: @escaping () -> Void = {}) -> some View {
        Button {
            // The first one ends up on top.
            core.edit { state in for id in ids.reversed() { state.pin(id,!pinned) } }
            done()
        } label: { Label(pinned ? "Unpin" : "Pin",systemImage:pinned ? "pin.slash" : "pin").shown() }
    }

    @ViewBuilder private func chatItem(_ entry: ChatRow) -> some View {
        if selecting {
            if entry.id != "you", !entry.id.hasPrefix("request:"), !entry.data.flag("blocked") {
                SelectableRow(id:entry.id,selected:$selected) { chatRow(entry,info:nil) }.chatLine(pinned:core.local.pinned.contains(entry.id))
            }
        } else { chatLink(entry) }
    }

    /// Pinned chats and folders are held and moved. In the order by unread ones their own order doesn’t show.
    private var movable: Bool { !unreadFirst && !selecting && query.isEmpty && !showArchive }

    private var checkedLinks: Set<String> { Set(core.linkedApps.map(\.id).filter { core.link($0)?.kind == .starting }) }

    @ViewBuilder private var friendRows: some View {
            if !selecting && !showArchive && home && query.isEmpty && !permissions.putAway && permissions.off(core) {
                NotificationsOff(closes:true)
                    .listRowInsets(EdgeInsets(top:8,leading:12,bottom:8,trailing:12)).listRowSeparator(.hidden).listRowBackground(Color.clear)
            }
            if !selecting && !showArchive && currentFolder == nil && query.isEmpty {
                let needs = core.needs.filter { activeApp == nil || $0.app == activeApp?.id }
                ForEach(needs) { NeedCard(need:$0) }
                if let app = activeApp { OlderCard(app:app) }
                if needs.isEmpty, let app = activeApp?.id, let link = core.link(app), link.kind == .down || link.kind == .starting && slowLinks.contains(app) { LinkLine(app:app) { aboutLink = activeApp } }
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
                AppDirectoryRows(query:query,manage:$linking)
            }
            ForEach(sorted) { entry in
                Group {
                    switch entry {
                    case .folder(let folder,let chats): folderItem(entry,folder,chats)
                    case .chat(let row): chatItem(row)
                    }
                }.moveDisabled(!movable || !core.local.pinned.contains(entry.id))
            }
            .onMove(perform:movable ? movePins : nil)
            // More can mean those of another app.
            let bare = activeApp?.count == 0 && rows.isEmpty && folders.isEmpty
            if activeApp != nil && query.isEmpty && rows.isEmpty && folders.isEmpty && core.ready && core.chatsReady && (bare || !core.moreChats) && core.older(activeApp?.id ?? "")?.contactsLoading != true {
                Words("No conversations yet").foregroundStyle(.secondary).listRowBackground(Color.clear)
            }
            if core.moreChats && !bare && !showArchive && (activeApp != nil || awaited) { MoreChats() }
            if !selecting, !query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty, core.ready {
                let foldered = foldered
                Section(words:"Messages") {
                    HistoryResults(model: history, archivedOnly: showArchive, includes: { shownHit($0,foldered) })
                }
            }
    }

    /// The list itself, in its order.
    private var chats: some View {
        let order = sorted.map(\.id)
        return List {
            friendRows
            // Room for the button under the last chat.
            if offersAssistant { Color.clear.frame(height:52).listRowBackground(Color.clear).listRowSeparator(.hidden).accessibilityHidden(true) }
        }
            .animation(reduced || place != here ? nil : .snappy(duration:0.35),value:order)
            // Another order starts at the top.
            .id(unreadFirst)
    }

    private func neighbour(_ side: Int) -> String?? {
        let ids = [nil] + core.linkedApps.map { Optional($0.id) }
        guard let at = ids.firstIndex(of:activeApp?.id), ids.indices.contains(at + side) else { return nil }
        return .some(ids[at + side])
    }

    private struct Pane: Identifiable {
        let id: String
        let tab: String?
        let side: Int
    }

    private var panes: [Pane] {
        let here = Pane(id:activeApp?.id ?? "",tab:activeApp?.id,side:0)
        guard toward != 0, let next = neighbour(toward) else { return [here] }
        return [here,Pane(id:next ?? "",tab:next,side:toward)]
    }

    private func pane(_ tab: String?) -> some View {
        var list = self
        list.beside = .some(tab)
        return list.chats
    }

    private func swiped(_ stays: Bool) {
        guard toward != 0 else { return }
        let next = neighbour(toward)
        withAnimation(reduced ? nil : .snappy(duration:0.28)) {
            if stays, let next {
                // From here on the other list is the one beside.
                appID = next
                toward = -toward
            } else { shift = 0; return }
            shift = 0
        } completion: { if shift == 0 { toward = 0 } }
    }

    /// The list, and the one beside it while they are swiped.
    private var lists: some View {
        let waiting = Set(sorted.filter(waits).map(\.id))
        let more = missesUnread ? core.linkedRows.count : -1
        return ZStack {
            ForEach(panes) { one in pane(one.tab).offset(x:CGFloat(one.side) * width + shift) }
        }
            .background {
                if showTabs && !selecting && query.isEmpty {
                    TabSwipe(leads:{ toward == 0 && neighbour($0) != nil },began:{ toward = $0; width = $1; shift = 0 },moved:{ shift = $0 },ended:swiped)
                }
            }
            // The search or the selection began in the middle of a swipe.
            .onChange(of:selecting || !query.isEmpty) { _,on in if on { toward = 0; shift = 0 } }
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
        lists
        .modifier(SortWords())
        .task(id:checkedLinks) {
            slowLinks.formIntersection(checkedLinks)
            guard slowLinks != checkedLinks else { return }
            do { try await Task.sleep(for:.milliseconds(1500)) } catch { return }
            slowLinks = checkedLinks
        }
        .task(id: selecting ? "" : query) { await history.update(selecting ? "" : query, in: nil, core: core) }
        .safeAreaInset(edge:.top, spacing:0) {
            VStack(spacing:0) {
                if showTabs && !selecting {
                    AppTabs(apps:core.linkedApps,appID:$appID,about:$aboutLink)
                }
                if !inside && !selecting { UpdateNote(banner:core.list.object("banner")) }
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
        .overlay(alignment:.bottomTrailing) { if offersAssistant { assistantButton } }
        .modifier(FolderNote())
        .safeAreaInset(edge:.bottom,spacing:0) {
            if selecting { selectionBar } else if !inside { MainBar() }
        }
        // The bar for the selected chats is in the same place.
        .onChange(of:selecting) { _,on in if on { ListNotes.shared.change = nil } }
        .onChange(of:core.folderBook) { _,next in
            if currentFolder != nil && next?.folder(currentFolder) == nil { leave() }
            selected = selected.filter { !$0.hasPrefix("folder:") || next?.folder(String($0.dropFirst(7))) != nil }
        }
        .onChange(of:core.folderAccount) { _,_ in
            finishSelection()
            ListNotes.shared.change = nil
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
                        NavigationLink { Join() } label: {
                            Words("Already use SZ Chat on another device? Link it").multilineTextAlignment(.center).frame(minHeight:44)
                        }
                    }
                }
            }
        }
        .modifier(ChatDeletion(rows:$deleting,done:finishSelection))
        .modifier(DeleteFolders(folders:$deletingFolders) { if let error = $0 { core.notice = error } else { finishSelection() } })
        .modifier(FolderActions(deed:$deed,done:finishSelection))
        .alert("Mute notifications",isPresented:Binding(get:{ muting != nil },set:{ if !$0 { muting = nil } }),presenting:muting) { ids in
            MuteTimes.choices { until in
                for id in ids { MuteTimes.shared.mute(id,until:until) }
                finishSelection()
            }
            Button("Cancel",role:.cancel) {}
        }
        .navigationDestination(item:$adding) { AddFriend(id:$0) }
        .navigationDestination(item:$channel) { Chat(id:$0) }
        .modifier(LeaveChannel(id:leaving?.id ?? "",name:leaving?.data.text("title") ?? "",asking:Binding(get:{ leaving != nil },set:{ if !$0 { leaving = nil } })))
        .coveredSheet(isPresented:$creating) { NewGroup { go(ChatDestination(conversation:$0)) } }
        // At the top: from the bottom it would slide over the message field of a chat being opened.
        .searchable(text: $query, placement: .navigationBarDrawer(displayMode: .always))
        .coveredSheet(item:$editor) { FolderEditor(edit:$0) }
        .coveredSheet(item:$moving) { FolderMover(what:$0) { ListNotes.shared.change = $0; finishSelection() } }
        .coveredSheet(item:$folderPick,onDismiss:{ editor = nextEditor; nextEditor = nil }) { pick in
            FolderSheet(chats:pick.chats,title:pick.title,tab:newTab) { ListNotes.shared.change = $0; finishSelection() } create: {
                nextEditor = FolderEdit(book:core.folderBook ?? pick.book,selected:pick.chats,app:activeApp,tab:newTab)
                folderPick = nil
            }
        }
        .navigationDestination(isPresented:$manage) { FolderManager() }
        .navigationDestination(isPresented:$linking) { LinkedApps() }
        .navigationDestination(item:$assistantChats) { AssistantChat(session:core.assistant,selected:Set($0),writing:$0.isEmpty) }
        .navigationBarTitleDisplayMode(showTabs || inside ? .inline : .large)
        .screen("Chats",title:selecting ? "\(selected.count) selected" : showArchive ? "Archived" : chosen?.name ?? ScreenCover.own("Chats"))
        .scanButton(!selecting)
        .toolbar {
            ToolbarItemGroup(placement:.topBarLeading) {
                if selecting { Button(words:"Cancel") { finishSelection() } }
                else if !inside {
                    if core.supportsFolders {
                        Menu {
                            if activeApp == nil || core.supportsLinkedChats {
                                Button { selecting = true } label: { Label("Select chats",systemImage:"checkmark.circle").shown() }
                                    .disabled(rows.isEmpty)
                            }
                            if let app = activeApp, core.supportsLinkedChats, let book = core.folderBook {
                                Button { editor = FolderEdit(book:book,app:app,tab:newTab) } label: { Label("New folder",systemImage:"folder.badge.plus").shown() }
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
                            Button { moving = FolderMove(folders:[folder]) } label: { Label("Move to folder",systemImage:"folder.badge.gearshape").shown() }
                        }
                        muteButton(folder)
                        Button { go(ChatDestination(folder:folder.id,info:true)) } label: { Label("Edit folder",systemImage:"folder").shown() }
                    } label: { Words("Edit") }
                } else {
                    SortButton()
                    if core.supportsGroups {
                        Menu {
                            if core.supportsCalls { Button { go(ChatDestination(calls:true)) } label: { Label("Calls",systemImage:"phone").shown() } }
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
        let ids = selected
        let folders = core.folderBook?.folders.filter { ids.contains("folder:" + $0.id) } ?? []
        let chats = allRows.filter { ids.contains($0.text("conversation_id")) }
        let chatIDs = Set(chats.map { $0.text("conversation_id") })
        return HStack(alignment:.top,spacing:0) {
            if folders.isEmpty {
                if let book = core.folderBook { barItem("Add to folder","folder.badge.plus") { pickFolders(book,chatIDs) } }
                let on = !showArchive
                barItem(on ? "Archive" : "Unarchive","archivebox") {
                    core.archive(sorted.map(\.id).filter(chatIDs.contains),on)
                    finishSelection()
                }
                let goes = chats.filter { ChatDeletion.can($0,core) }
                barItem("Delete","trash",.red) {
                    if goes.count == 1, let id = goes.first?.text("conversation_id"), ChannelChat.isRef(id) { leaving = ChatRow(id:id,data:goes[0]) }
                    else { deleting = goes }
                }.disabled(goes.isEmpty)
            } else {
                if core.nestsFolders { barItem("Move to folder","folder.badge.gearshape") { moving = FolderMove(folders:folders,chats:chatIDs) } }
                if chats.isEmpty { barItem(folders.count == 1 ? "Delete folder" : "Delete folders","trash",.red) { deletingFolders = folders } }
            }
            Menu { more(ids,folders,chats) } label: { barLabel("More","ellipsis.circle") }
        }.disabled(ids.isEmpty || core.editingFolders).padding(.horizontal,8).padding(.vertical,8).background(.bar)
    }

    @ViewBuilder private func more(_ ids: Set<String>, _ folders: [ChatFolder], _ chats: [JSON]) -> some View {
        pinButton(sorted.map(\.id).filter(ids.contains),ids.isSubset(of:core.local.pinned),done:finishSelection)
        if folders.count == 1, chats.isEmpty, let folder = folders.first {
            Button { deed = .rename(folder) } label: { Label("Rename",systemImage:"pencil").shown() }
            if core.sharesFolders { Button { deed = .picture(folder) } label: { Label("Change picture",systemImage:"photo").shown() } }
            muteButton(folder,done:finishSelection)
        }
        if folders.isEmpty {
            let unread = chats.filter(ChatSort.unread)
            if unread.isEmpty {
                Button { core.edit { state in for row in chats { state.markUnread(row.text("conversation_id"),true) } }; finishSelection() }
                    label: { Label("Mark as unread",systemImage:"message.badge").shown() }
            } else { Button { unread.forEach(core.markRead); finishSelection() } label: { Label("Mark as read",systemImage:"checkmark.message").shown() } }
            let quiet = chats.filter(mutable)
            if !quiet.isEmpty {
                if quiet.allSatisfy({ $0.flag("muted") }) {
                    Button { core.unmute(quiet); finishSelection() } label: { Label("Unmute",systemImage:"bell").shown() }
                } else { Button { muting = Set(quiet.map { $0.text("conversation_id") }) } label: { Label("Mute",systemImage:"bell.slash").shown() } }
            }
            if !ids.contains(where:{ LinkedChat.outside($0) && !LinkedChat.isRef($0) || core.leftAlone($0) }) {
                Button {
                    assistantChats = ids.sorted()
                    finishSelection()
                } label: { Label("Assistant",systemImage:"sparkles").shown() }
                    .disabled(!ids.isSubset(of:Set(core.assistant.chats(core).map(\.id))))
            }
        }
    }

    private func barLabel(_ title: StaticString, _ sign: String) -> some View {
        VStack(spacing:4) {
            Image(systemName:sign).shown().font(.title3).frame(height:24)
            Words(title).font(.caption2).lineLimit(1).minimumScaleFactor(0.7)
        }.frame(maxWidth:.infinity,minHeight:46).contentShape(Rectangle())
    }

    private func barItem(_ title: StaticString, _ sign: String, _ color: Color? = nil, _ action: @escaping () -> Void) -> some View {
        Button(action:action) { barLabel(title,sign) }.tint(color)
    }

    private func mutable(_ row: JSON) -> Bool {
        LinkedChat.quiets(row) || GroupChat.rawID(row.text("conversation_id")) != nil && core.mutesGroups
    }

    /// Where a folder goes that is made here. On the page of a folder and in the archive nothing is chosen.
    private var newTab: String? { inside ? nil : core.tabName(activeApp?.id) }

    private func pickFolders(_ book: FolderBook, _ ids: Set<String>) {
        let one = ids.count == 1 ? allRows.first(where:{ $0.text("conversation_id") == ids.first })?.text("title").nonempty : nil
        folderPick = FolderPick(book:book,chats:ids,title:one ?? (ids.count == 1 ? "1 chat" : "\(ids.count) chats"))
    }

    private func addToFolder(_ book: FolderBook, _ ids: Set<String>) -> some View {
        Button { pickFolders(book,ids) } label: { Label("Add to folder",systemImage:"folder.badge.plus").shown() }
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

    /// What can be done with a chat that is held.
    @ViewBuilder private func chatMenu(_ entry: ChatRow) -> some View {
        let id = entry.id, row = entry.data
        if !id.hasPrefix("request:"), row.text("request_direction").isEmpty, !row.flag("blocked") {
            pinButton([id],core.local.pinned.contains(id))
            if ChatSort.unread(row) {
                if (row["unread_count"] as? Int ?? 0) > 0 || core.local.markedUnread(id) {
                    Button { core.markRead(row) } label: { Label("Mark as read",systemImage:"checkmark.message").shown() }
                }
            } else {
                Button { core.edit { $0.markUnread(id,true) } } label: { Label("Mark as unread",systemImage:"message.badge").shown() }
            }
            if mutable(row) {
                if row.flag("muted") { Button { core.unmute([row]) } label: { Label("Unmute",systemImage:"bell").shown() } }
                else { Menu { MuteTimes.choices { MuteTimes.shared.mute(id,until:$0) } } label: { Label("Mute",systemImage:"bell.slash").shown() } }
                AlwaysNotifyButton(chat:row)
            }
            Button { core.archive([id],!showArchive) } label: { Label(showArchive ? "Unarchive" : "Archive",systemImage:"archivebox").shown() }
            if core.supportsFolders, id != "you" {
                if let book = core.folderBook {
                    addToFolder(book,[id])
                    removeButton(id)
                }
                Button { selected = [id]; selecting = true } label: { Label("Select",systemImage:"checkmark.circle").shown() }
            }
            if core.local.drafts[id] != nil {
                Button { core.edit { $0.update(Draft(),in:id) } } label: { Label("Discard draft",systemImage:"pencil.slash").shown() }
            }
            if ChannelChat.isRef(id) {
                Button(role:.destructive) { leaving = entry } label: { Label("Remove from chats",systemImage:"minus.circle").shown() }
            } else if ChatDeletion.can(row,core) {
                Button(role:.destructive) { deleting = [row] } label: { Label("Delete chat",systemImage:"trash").shown() }
            }
        } else if row.flag("blocked"), ChatDeletion.can(row,core) {
            Button(role:.destructive) { deleting = [row] } label: { Label("Delete chat",systemImage:"trash").shown() }
        }
    }

    private func chatRow(_ entry: ChatRow, info: (() -> Void)?) -> some View {
        let row = entry.data
        let pinned = core.local.pinned.contains(entry.id)
        let draft = core.local.drafts[entry.id]
        return ChatLine(time:row.text("time_label"),state:draft == nil ? row.text("newest_state") : "",pinned:pinned) {
            RowPicture(open:info) {
                Avatar(row:row,marked:!((activeApp ?? chosen.flatMap(core.tab)).map { LinkedChat.inApp(entry.id,$0.id) } ?? false),size:60)
            }
        } title: {
            Text(name:row.text("title")).font(.callout.weight(.semibold)).lineLimit(1)
            if row.flag("muted") {
                Image(systemName:"bell.slash.fill").shown().font(.caption).foregroundStyle(.tertiary).accessibilityLabel("Muted")
            }
        } message: {
            if let draft {
                Text("Draft: ").foregroundStyle(.red) + MessageWords.line(draft.body.isEmpty ? draft.quote : draft.body).foregroundStyle(.secondary)
            } else if !row.object("presence").text("typing").isEmpty {
                let now = row.object("presence")
                Text(verbatim:now.text("short").nonempty ?? now.text("label")).foregroundStyle(.tint)
            } else {
                MessageWords.line(row.text("subtitle")).foregroundStyle(.secondary)
            }
        } signs: {
            RouteBadge(row.object("route"))
            if row.flag("mentioned") {
                Image(systemName:"at").shown().font(.subheadline.bold()).foregroundStyle(.tint).accessibilityLabel("You were mentioned")
            }
            if let unread = row["unread_count"] as? Int, unread > 0 {
                UnreadBadge(count:unread,quiet:row.flag("muted"))
            } else if row.flag("unread") {
                Circle().fill(row.flag("muted") ? AnyShapeStyle(Color.gray) : AnyShapeStyle(.tint)).frame(width:12,height:12).padding(.top,4).accessibilityLabel("Unread")
            }
        }
    }

    private func chatLink(_ entry: ChatRow) -> some View {
        let pinned = core.local.pinned.contains(entry.id)
        let info = InfoPage.has(entry.data) ? { go(ChatDestination(conversation:entry.id,info:true)) } : nil
        return NavigationLink(value: ChatDestination(conversation:entry.id)) { chatRow(entry,info:info) }
            .rowPage(ChannelChat.isRef(entry.id) ? "Channel info" : GroupChat.rawID(entry.id) != nil || entry.data.flag("group") ? "Group info" : "Contact info",info)
            .contextMenu { chatMenu(entry) }
            .chatLine(pinned:pinned)
            .swipeActions(edge: .leading) {
                Button {
                    core.edit { $0.togglePin(entry.id) }
                } label: {
                    Label(pinned ? "Unpin" : "Pin", systemImage: pinned ? "pin.slash" : "pin")
                }.tint(.orange)
            }
            .swipeActions(edge: .trailing) {
                Button {
                    core.archive([entry.id],!showArchive)
                } label: {
                    Label(showArchive ? "Unarchive" : "Archive", systemImage: "archivebox")
                }.tint(.blue)
            }
    }

}

struct Profile: View {
    /// Not where the search opens this page at one of its rows.
    var searches = true
    @EnvironmentObject var core: Friends
    @StateObject private var storage = StorageUse()
    @State private var words = ""
    @State private var searching = false
    @State private var found: FoundPlace?
    @State private var sheet: FoundPlace?

    var body: some View {
        if searches {
            Group {
                if words.allSatisfy(\.isWhitespace) { rows }
                else { SettingsResults(words:words,open:{ if $0.place.isSheet { sheet = $0 } else { found = $0 } },session:core.assistant,storage:storage) }
            }
            .screen("Settings")
            .scanButton()
            .searchable(text:$words,isPresented:$searching,placement:.navigationBarDrawer(displayMode:.always),prompt:Text(ScreenCover.own("Search settings")))
            .autocorrectionDisabled().textInputAutocapitalization(.never)
            .navigationDestination(item:$found) { FoundPage($0) }
            .coveredSheet(item:$sheet) { FoundPage($0) }
            .onChange(of:searching) { _,on in if on { ask() } }
            // What was opened may have changed it.
            .onAppear { if searching { ask() } }
            .onChange(of:core.folderAccount) { _,_ in words = ""; searching = false; found = nil; sheet = nil }
        } else {
            rows.leadsToRow().screen("Settings").scanButton()
        }
    }

    /// What some rows are only there for.
    private func ask() {
        guard core.ready else { return }
        if core.offered.contains("storage.chats") { storage.load() }
        if core.supportsTranslation { Translation.shared.load() }
    }

    private var rows: some View {
        Form {
            Section {
                NavigationLink { LinkedDevices() } label: { Label("Devices", systemImage: "iphone.and.arrow.forward").shown() }
                if core.supportsFolders {
                    NavigationLink { FolderManager() } label: { Label("Chat folders",systemImage:"folder").shown() }
                }
                if core.supportsPlugins {
                    NavigationLink { LinkedApps() } label: { Label("Linked apps",systemImage:"square.grid.2x2").shown() }
                }
                if core.supportsFolders {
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
                NavigationLink { DataAndStorage() } label: { Label("Data and storage",systemImage:"internaldrive").shown() }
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
                    }.disabled(core.savingRelay).findable("Debug mode")
                } footer: {
                    Words("Show a privacy note in message info.")
                }
            }
            ProfileLinks()
            if core.supportsFeedback { FeedbackSettings() }
            Section { NavigationLink { Licenses() } label: { Label("Licenses",systemImage:"doc.text").shown() } }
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
            if data.text("state") == "idle" {
                Words("Enter the Friends ID from your other device. You’ll approve this device there.").foregroundStyle(.secondary)
            } else if !data.text("message").isEmpty {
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
