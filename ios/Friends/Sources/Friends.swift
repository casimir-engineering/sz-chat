import Combine
import Foundation
import SwiftUI
import UIKit

final class Friends: ObservableObject {
    static let shared = Friends()
    /// What is asked for now is for the Assistant at work.
    @TaskLocal static var forAssistant = false
    let plugin = FriendsPlugin()
    @Published var ready = false
    private(set) var supportsPushWake = false
    private(set) var supportsPushMutes = false
    @Published var profile: JSON = [:]
    @Published var list: JSON = [:]
    @Published var supportsCalls = false
    @Published var supportsGroupCalls = false
    @Published var supportsGroupMedia = false
    @Published var supportsGroups = false
    @Published var supportsFolders = false
    /// A folder can be in another one.
    private(set) var nestsFolders = false
    /// The person can choose the tab a folder is in.
    private(set) var placesFolders = false
    /// A folder can be muted.
    @Published private(set) var mutesFolders = false
    @Published var folderBook: FolderBook?
    @Published var editingFolders = false
    @Published var foldersFailed = false
    /// Until then a chat that is in a folder could show up in the main list, or a folder without its chats.
    /// Before that the list would be missing the people, and jump when they come.
    var chatsReady: Bool { foldersReady && appsReady }
    var foldersReady: Bool { !supportsFolders || (!listSubscription.isEmpty && (folderBook != nil || foldersFailed)) }
    let assistant = AssistantSession()
    var folderAccount: String { device }
    var choices: [ChatChoice] { ChatChoice.available(groupRows + personRows) }
    @Published var supportsPlugins = false
    @Published var apps = [LinkedApp]()
    @Published var appsLoaded = false
    @Published var appsFailed = false
    @Published var appRevision = 0
    @Published var appLaunch: String?
    @Published var linking = false
    @Published var supportsLinkedChats = false
    @Published var connections = [AppConnection]()
    @Published var dismissedConnections = Set(UserDefaults.standard.stringArray(forKey:"dismissedConnections") ?? []) {
        didSet { UserDefaults.standard.set(dismissedConnections.sorted(),forKey:"dismissedConnections") }
    }
    @Published var connectionsLoaded = false
    var connectionsRequest = UUID()
    var pluginsRevision: Int?
    var connectionsRefresh: DispatchWorkItem?
    @Published var scanning = false
    /// It was opened to add an app.
    @Published var scanningApp = false
    /// The page for older messages of a linked app.
    @Published var bringing: OlderStart?
    @Published var supportsFeedback = false
    /// What the library offers.
    @Published private(set) var offered = Set<String>()
    /// Friends check each other by scanning a code or by three words.
    var compares: Bool { offered.contains("compare") }
    private var foldersRevision: Int?
    /// A szchat:// link from another app. It is asked about like a scanned code.
    @Published var openedLink: OpenedLink?
    @Published var openedTarget: ScanTarget?
    var appsRefresh: DispatchWorkItem?
    var appsRequest = UUID()
    var linkedApps: [LinkedApp] { apps.filter(\.linked) }
    /// Until then an app's own contact could show up among the chats.
    var appsReady: Bool { !supportsPlugins || (appsLoaded && (connectionsLoaded || !supportsLinkedChats)) }
    var connectedPeers: Set<String> { Set(connections.map(\.peer).filter { !$0.isEmpty }) }
    var carrierIDs: Set<String> { Set(linkedApps.map(\.peer)).union(connectedPeers) }
    var personRows: [JSON] { chatRows.filter { !ChannelChat.isRef($0.text("conversation_id")) } }
    /// Chats with friends and channels, in the library’s order.
    var chatRows: [JSON] {
        let raw = list.rows("rows")
        guard supportsPlugins else { return raw }
        guard appsReady else { return [] }
        let hidden = carrierIDs
        return raw.filter { !hidden.contains($0.text("conversation_id")) && !LinkedChat.isRef($0.text("conversation_id")) }
    }
    var channelChoices: [ChatChoice] { ChatChoice.available(chatRows.filter { ChannelChat.isRef($0.text("conversation_id")) }) }
    /// Chats of linked apps, private and groups.
    var linkedRows: [JSON] {
        guard appsReady else { return [] }
        return list.rows("rows").filter { LinkedChat.isRef($0.text("conversation_id")) && shows($0.text("conversation_id")) }
    }
    var linkedChoices: [ChatChoice] { ChatChoice.available(linkedRows) }
    private var listSubscription = ""
    private var loadingChats = false
    var moreChats: Bool { list.flag("more_linked") }

    func loadMoreChats() {
        guard ready, moreChats, !loadingChats, !listSubscription.isEmpty else { return }
        loadingChats = true
        call("load_earlier",["subscription":listSubscription],showResultMessage:false,
             failure:{ [weak self] _ in self?.loadingChats = false }) { [weak self] _ in self?.loadingChats = false }
    }
    var canUndoAssistant: Bool { folderBook?.canUndo == true || local.assistantUndo != nil }

    @Published var supportsMesh = false
    @Published var supportsGroupSearch = false
    @Published var supportsOwnerGroups = false
    @Published var supportsTranslation = false
    /// Single messages, and a chat from its next message on.
    @Published var translatesSingle = false
    /// A deleted chat leaves the list, and its friend or group stays.
    @Published var deletesChats = false
    /// Friends are told up to which message their chat was on screen.
    @Published var tellsSeen = false
    @Published var supportsVoiceText = false
    @Published var supportsStickers = false
    /// Any picture can become a sticker, not only what a chat shows as one.
    @Published var makesStickers = false
    /// Its creator can give a group another name or a picture.
    @Published var changesGroups = false
    @Published var mutesGroups = false
    @Published var managesMembers = false
    @Published var groupRows: [JSON] = []
    @Published var nearby: JSON = [:]
    private var nearbySubscription = ""
    private var nearbySession: UUID?

    private var nearbyOwners = Set<UUID>()

    // Navigation and appearance changes can briefly mount the old and new views together.
    func watchNearby(_ visible: Bool, owner: UUID? = nil) {
        if let owner {
            if visible {
                nearbyOwners.insert(owner)
                if nearbySession != nil { return }
            } else {
                nearbyOwners.remove(owner)
                if !nearbyOwners.isEmpty { return }
            }
        } else { nearbyOwners.removeAll() }
        nearbySession = nil
        if ready && !nearbySubscription.isEmpty { call("unsubscribe", ["subscription":nearbySubscription]) }
        nearbySubscription = ""
        nearby = [:]
        guard visible, ready else { return }
        let session = UUID()
        nearbySession = session
        call("subscribe", ["view":"nearby"]) { [weak self] result in
            guard let self else { return }
            let key = result.text("subscription")
            if self.nearbySession == session { self.nearbySubscription = key }
            else if !key.isEmpty { self.forget(key) }
        }
    }

    @Published var settings: JSON = [:]
    @Published var join: JSON = [:]
    @Published var chat: JSON = [:] { didSet { chatTurn &+= 1 } }
    /// Counts the changes of the open chat, so that the page needn’t compare its messages.
    private(set) var chatTurn = 0
    @Published var notice: String?
    @Published private(set) var local = ChatState()
    let alertDestination = PassthroughSubject<String, Never>()
    /// One message of a chat, from a page about that chat.
    let showInChat = PassthroughSubject<ChatDestination, Never>()
    private(set) var vault: LocalVault?
    private var device = ""
    private var openingVault: String?
    private var vaultProblem = ""
    /// What was typed before is here, or can’t be read. Until then something new would replace it.
    var draftsRead: Bool { vault != nil || !device.isEmpty && vaultProblem == device }
    // Changes made before the saved state of that device could be opened.
    private var unsaved: [String: ChatState] = [:]
    /// This profile's ID to show, copy or scan. Empty while it is being set up, as it may still change.
    var ownID: String {
        let id = profile.object("id")
        return id.text("state") == "setting_up" ? "" : id.text("friends_id")
    }
    var pushAccount: PushAccount? {
        let id = ownID
        // Only the native profile's own-device row defines the local scope.
        guard ready, !id.isEmpty, !device.isEmpty, list.object("footer").text("friends_id") == id else { return nil }
        return PushAccount(friendsID: id, deviceID: device)
    }
    private let saves = DispatchQueue(label: "app.shenzhen.messenger.cache")
    private var saveTask: DispatchWorkItem?
    private(set) var selected: String?
    private(set) var sceneActive = false
    private var canSetFocus = false
    private(set) var focusedThread: String?

    func sceneChanged(active: Bool) {
        sceneActive = active
        if active { refreshApps(); openVault() }
        watchChannels()
        reconcileRelay()
        publishFocus()
    }

    /// Under the app lock no conversation is held open, as holding one marks it read.
    func lockChanged() {
        guard let selected else { return }
        if AppLock.shared.locked {
            let there = Self.written(chat)
            regain = there.first.map { Regain(chat:selected,oldest:$0.text("item_id"),count:there.count) }
            if ready, let conversation { forget(conversation) }
            selection = UUID()
            conversation = nil
            jumping = nil
        } else {
            let was = regain
            open(selected,at:chat.flag("has_later") ? chat.text("highlight_item_id").nonempty : nil,reading:reading,open:onlyOpen)
            // Nobody jumped now.
            JumpMark.seen = selection
            if let was, was.chat == selected, !chat.flag("has_later") {
                regain = was
                DispatchQueue.main.asyncAfter(deadline:.now() + 2) { [weak self] in self?.settle(was.id) }
            }
        }
    }

    /// How far back the open chat was loaded before the lock.
    private struct Regain {
        let id = UUID()
        let chat: String, oldest: String, count: Int
        /// From where more was asked for since.
        var asked = ""
        /// What came last, and isn’t shown yet.
        var latest: JSON?
    }
    private var regain: Regain?

    /// The library puts a line with the date above every page. It says nothing about how far back that goes.
    private static func written(_ chat: JSON) -> [JSON] { chat.rows("items").filter { $0.text("kind") != "day" } }

    /// After unlocking, the chat stays as it was on screen until what was there is loaded again, or two seconds are
    /// over. Otherwise somebody who had scrolled up would lose the place.
    private func show(_ data: JSON) {
        let rows = Self.written(data)
        guard let was = regain, was.chat == data.text("conversation_id"), data.flag("has_earlier"), let first = rows.first?.text("item_id"),
              rows.count < was.count, !rows.contains(where:{ $0.text("item_id") == was.oldest }) else {
            regain = nil
            chat = data
            return
        }
        regain?.latest = data
        guard was.asked != first else { return }
        regain?.asked = first
        earlier { [weak self] in self?.settle(was.id) }
    }

    private func settle(_ id: UUID) {
        guard let was = regain, was.id == id else { return }
        regain = nil
        if let latest = was.latest, selected == was.chat { chat = latest }
    }

    @Published private(set) var savingRelay = false

    func setRelay(_ field: String, _ value: Any) {
        guard ready, supportsMesh, !savingRelay else { return }
        savingRelay = true
        if field == "bitchat" && value as? Bool == false {
            DispatchQueue.main.async { BitChatBLE.shared.stop() }
        }
        call("set_mesh", [field: value], showResultMessage: false, failure: { [weak self] _ in
            self?.savingRelay = false
            self?.notice = "Couldn’t save relay settings."
            self?.reconcileRelay()
        }) { [weak self] saved in
            self?.settings["mesh"] = saved
            self?.savingRelay = false
            self?.reconcileRelay()
        }
    }

    private var relayActive: Bool {
        ready && sceneActive && supportsMesh && settings.object("mesh").flag("bitchat") && DirectCalls.shared.idleForRelay
    }

    func reconcileRelay() {
        #if !LOCAL_ONLY && !targetEnvironment(simulator)
        DispatchQueue.main.async { [weak self] in
            guard let self, self.relayActive else { BitChatBLE.shared.stop(); return }
            guard !self.savingRelay else { return }
            BitChatBLE.shared.start { [weak self] packet, fanout, finish in
                guard let self, self.relayActive else { finish(nil, 0); return }
                let size = packet.count
                self.call("relay_bitchat", ["packet": packet.base64EncodedString(), "fanout": fanout],
                          showResultMessage: false, failure: { _ in finish(nil, 0) }) { result in
                    guard let delay = result["delay_ms"] as? Int, (10...70).contains(delay),
                          let data = Data(base64Encoded: result.text("packet")), data.count == size else {
                        finish(nil, 0)
                        return
                    }
                    finish(data, delay)
                }
            }
        }
        #endif
    }

    private func publishFocus() {
        guard ready, canSetFocus else { return }
        let next = sceneActive ? selected : nil
        focus(on: covered || !reading ? nil : next)
    }

    private func focus(on next: String?) {
        guard focusedThread != next else { return }
        focusedThread = next
        if let next {
            PrivateNotifications.shared.clear(next)
            call("set_focus", ["conversation_id": next], failure: { _ in }, done: nil)
        } else {
            call("set_focus", ["conversation_id": NSNull()], failure: { _ in }, done: nil)
        }
    }
    private var conversation: String?
    private var canPreview = false
    private(set) var previews: [String: JSON] = [:] { didSet { previewTurn &+= 1 } }
    /// Counts up whenever what is known of the chats before they are open changes.
    private(set) var previewTurn = 0
    private var warm: [String: String] = [:]
    /// New with every opening of a chat and every jump in it.
    private(set) var selection = UUID()
    private var failures: [String: (JSON) -> Void] = [:]
    /// Views that were looked at once, for the Assistant. They never reach the screen.
    /// Their snapshots come before the reply that says whose they are, so they wait here, by chat.
    var glances: [String: [JSON]] = [:]
    var glanced = Set<String>()
    private var pending: [String: (JSON) -> Void] = [:]
    private var silentResults = Set<String>()
    private var request = 1
    private var frameLimit = 8 * 1024 * 1024
    private let writes = DispatchQueue(label: "app.shenzhen.messenger.frames")

    private init() {
        FriendsNotifications.shared.install()
        try? FileManager.default.removeItem(at:PendingMedia.staging)
        try? FileManager.default.removeItem(at:SmallPicture.folder)
        NotificationCenter.default.addObserver(forName: UIApplication.protectedDataDidBecomeAvailableNotification,
                                               object: nil, queue: .main) { [weak self] _ in self?.openVault() }
        if FirstUnlock.over { friends_start() }
        else {
            FirstUnlock.then { [weak self] in
                // The settings couldn’t be read either.
                if let kept = UserDefaults.standard.stringArray(forKey:"dismissedConnections") { self?.dismissedConnections = Set(kept) }
                friends_start()
                // The unlock leaves the app in the background, unless the person opens it.
                DispatchQueue.main.async { Leaving.shared.left() }
            }
        }
    }

    /// Never for a locked iPhone, see `FirstUnlock`. It goes if the bridge gets through after all.
    private static let shut = "Couldn’t open your chats. Close SZ Chat and open it again."

    private func loadLocal(_ data: JSON) {
        let next = data.object("devices").rows("rows").first { $0.flag("this_computer") }?.text("device_id") ?? ""
        guard device != next else { return }
        flush()
        if vault == nil && !device.isEmpty && local != ChatState() { unsaved[device] = local }
        device = next
        resetApps()
        if !next.isEmpty { refreshApps(now:true); refreshConnections() }
        assistant.disconnect()
        folderBook = nil
        foldersFailed = false
        editingFolders = false
        FolderSteps.shared.pause()
        if !next.isEmpty && supportsFolders { refreshFolders(); assistant.refresh(core:self) }
        vault = nil
        local = unsaved.removeValue(forKey: next) ?? ChatState()
        openVault()
    }

    /// A push can start the app while the phone is locked, when neither the key nor the file is readable.
    /// Unlocking or returning to the app tries again.
    private func openVault() {
        CallHistory.shared.open()
        let next = device
        guard vault == nil, !next.isEmpty, openingVault != next,
              UIApplication.shared.isProtectedDataAvailable else { return }
        openingVault = next
        saves.async {
            let opened = Result { () throws -> (LocalVault, ChatState) in
                let storage = try LocalVault(device: next)
                return (storage, try storage.read())
            }
            DispatchQueue.main.async {
                if self.openingVault == next { self.openingVault = nil }
                guard self.device == next, self.vault == nil else { return }
                switch opened {
                case .success((let storage, var state)):
                    state.adoptLinkedDrafts()
                    let fresh = self.local
                    state.merge(fresh)
                    self.local = state
                    self.vault = storage
                    if fresh != ChatState() { self.edit { _ in } }
                    self.assistant.settle(core:self)
                    PrivateNotifications.shared.deliver()
                case .failure:
                    guard self.vaultProblem != next else { return }
                    self.vaultProblem = next
                    self.notice = "Couldn’t open your drafts and pinned chats. Close SZ Chat and open it again. Until then, new drafts and pins may be lost."
                }
            }
        }
    }

    func flush() {
        guard let item = saveTask else { return }
        saveTask = nil
        item.cancel()
        guard let vault else { return }
        let state = local
        do { try saves.sync { try vault.write(state) } }
        catch { notice = "Couldn’t save changes on this device." }
    }

    func edit(_ mutate: (inout ChatState) -> Void) {
        mutate(&local)
        guard let vault else { return }
        saveTask?.cancel()
        let state = local
        let task = DispatchWorkItem { [weak self] in
            do { try vault.write(state) }
            catch { DispatchQueue.main.async { self?.notice = "Couldn’t save changes on this device." } }
        }
        saveTask = task
        saves.asyncAfter(deadline: .now() + .milliseconds(250), execute: task)
    }

    private func write(_ frame: JSON) {
        let limit = frameLimit
        writes.async {
            let bytes = try? JSONSerialization.data(withJSONObject:frame, options:[.withoutEscapingSlashes])
            if let bytes, bytes.count <= limit, String(decoding:bytes,as:UTF8.self).withCString({ friends_send($0) }) {
                return
            }
            let oversized = (bytes?.count ?? 0) > limit
            DispatchQueue.main.async {
                let id = frame.text("id")
                self.pending.removeValue(forKey:id)
                self.silentResults.remove(id)
                if let failure = self.failures.removeValue(forKey:id) {
                    failure(["code":oversized ? "frame_too_large" : "disconnected"])
                } else {
                    self.notice = oversized ? "That’s too much for SZ Chat to send at once." : "SZ Chat was interrupted. Please try again."
                }
            }
        }
    }

    func call(_ type: String, _ fields: JSON = [:], done: ((JSON) -> Void)? = nil) {
        call(type, fields, failure:nil, done:done)
    }

    func call(_ type: String, _ fields: JSON, showResultMessage: Bool = true,
              failure: ((JSON) -> Void)?, done: ((JSON) -> Void)?) {
        guard ready else {
            if let failure { failure(["code": "disconnected"]) }
            else { notice = "SZ Chat is starting. Please try again." }
            return
        }
        request += 1
        let id = String(request)
        var frame = fields
        frame["type"] = type
        frame["id"] = id
        // The library then refuses the chats that a linked app keeps from AI. Undo has to put back a folder with all its chats.
        if Self.forAssistant && type != "chat_folders_apply" { frame["assistant"] = true }
        failures[id] = failure
        pending[id] = done
        if !showResultMessage { silentResults.insert(id) }
        write(frame)
    }

    func receive(_ frame: JSON) {
        switch frame.text("type") {
        case "connected":
            if notice == Self.shut { notice = nil }
            let client: JSON = ["app_id": "app.shenzhen.messenger", "app_name": "SZ Chat",
                                "app_version": "0.5.0", "toolkit": "ios", "reveal_in": "Files",
                                "pid": ProcessInfo.processInfo.processIdentifier, "url_scheme": "szmessenger"]
            write(["type": "hello", "id": "1", "protocol": ["major": 1, "minor": 0, "min_major": 1],
                   "client": client, "embedded_helper": NSNull(), "capabilities": ["attach.items", "drop.files", "files.private", "needs_you", "link_state", "history_import", "send.files", "groups", "groups.files", "groups.members", "groups.mention", "groups.search", "chat.folders", "chats.captions", "chats.presence", "chat.plugins", "chat.plugins2", "chats.linked", "chats.channels", "feedback.v1", "files.auto", "mesh.relay", "calls.direct", "calls.history", "calls.group", "calls.group.media", "notifications.focus", "notifications.ask", "szchat.notifications", "nearby.requests", "nearby.found", "push.wake.v1", "stickers", "compare", "contacts.add", "chats.ai", "edit.confirm"] + (ReadTo.on ? ["chats.seen"] : []) + Translation.capabilities + VoiceText.capabilities,
                   "open_formats": PrivateMedia.formats, "locale": Locale.preferredLanguages.first ?? "en"])
        case "welcome":
            frameLimit = frame.object("limits")["max_frame_bytes"] as? Int ?? 8 * 1024 * 1024
            offered = Set(frame["capabilities"] as? [String] ?? [])
            supportsPlugins = (frame["capabilities"] as? [String] ?? []).contains("chat.plugins")
            supportsLinkedChats = supportsPlugins && (frame["capabilities"] as? [String] ?? []).contains("chat.plugins2")
            supportsFolders = (frame["capabilities"] as? [String] ?? []).contains("chat.folders")
            nestsFolders = (frame["capabilities"] as? [String] ?? []).contains("chat.folders.nested")
            placesFolders = nestsFolders && (frame["capabilities"] as? [String] ?? []).contains("chat.folders.tabs")
            mutesFolders = supportsFolders && (frame["capabilities"] as? [String] ?? []).contains("chat.folders.mute")
            supportsFeedback = (frame["capabilities"] as? [String] ?? []).contains("feedback.v1")
            deletesChats = (frame["capabilities"] as? [String] ?? []).contains("chats.delete")
            tellsSeen = ReadTo.on && (frame["capabilities"] as? [String] ?? []).contains("chats.seen")
            translatesSingle = (frame["capabilities"] as? [String] ?? []).contains("translate.v2")
            supportsTranslation = (frame["capabilities"] as? [String] ?? []).contains("translate.v1")
            supportsVoiceText = (frame["capabilities"] as? [String] ?? []).contains("voice.text.v1")
            supportsStickers = (frame["capabilities"] as? [String] ?? []).contains("stickers")
            makesStickers = (frame["capabilities"] as? [String] ?? []).contains("stickers.file")
            supportsMesh = (frame["capabilities"] as? [String] ?? []).contains("mesh.relay")
            supportsPushWake = (frame["capabilities"] as? [String] ?? []).contains("push.wake.v1")
            supportsPushMutes = (frame["capabilities"] as? [String] ?? []).contains("push.mutes.v1")
            canSetFocus = (frame["capabilities"] as? [String] ?? []).contains("notifications")
            canPreview = (frame["capabilities"] as? [String] ?? []).contains("conversation.preview")
            ready = true
            if supportsTranslation { Translation.shared.load() }
            watchChannels()
            SpokenNames.load()
            // The library answers one after the other. First what the chat list waits for (`chatsReady`): with the profile
            // come the apps, their connections and the folders.
            for view in ["profile", "list", "settings", "join"] { call("subscribe", ["view": view]) }
            supportsCalls = (frame["capabilities"] as? [String] ?? []).contains("calls.direct")
            supportsGroups = (frame["capabilities"] as? [String] ?? []).contains("groups")
            supportsGroupSearch = supportsGroups && (frame["capabilities"] as? [String] ?? []).contains("groups.search")
            supportsGroupCalls = supportsCalls && supportsGroups && (frame["capabilities"] as? [String] ?? []).contains("calls.group")
            // A new connection has not said yet whether a call is waiting.
            DirectCalls.shared.changed()
            supportsGroupMedia = supportsGroupCalls && (frame["capabilities"] as? [String] ?? []).contains("calls.group.media")
            supportsOwnerGroups = (frame["capabilities"] as? [String] ?? []).contains("groups.owner")
            changesGroups = supportsGroups && (frame["capabilities"] as? [String] ?? []).contains("groups.change")
            mutesGroups = supportsGroups && (frame["capabilities"] as? [String] ?? []).contains("groups.mute")
            managesMembers = supportsGroups && (frame["capabilities"] as? [String] ?? []).contains("groups.members")
            if supportsGroups { call("subscribe", ["view": "groups"]) }
            if let selected { open(selected,reading:reading,open:onlyOpen) }
            #if LOCAL_ONLY || targetEnvironment(simulator)
            if !ProcessInfo.processInfo.arguments.contains("-noDiscovery") { call("activate") }
            #else
            call("activate")
            #endif
        case "unavailable", "disconnected", "goodbye":
            PrivateNotifications.shared.reset()
            PushWake.shared.disconnected()
            ready = false
            savingRelay = false
            supportsMesh = false
            supportsPlugins = false
            supportsLinkedChats = false
            supportsFeedback = false
            supportsTranslation = false
            translatesSingle = false
            deletesChats = false
            tellsSeen = false
            supportsVoiceText = false
            supportsStickers = false
            makesStickers = false
            Stickers.shared.pause()
            SendAgain.shared.reset()
            Translation.shared.reset()
            foldersRevision = nil
            resetApps()
            supportsFolders = false
            mutesFolders = false
            reconcileRelay()
            supportsPushWake = false
            supportsPushMutes = false
            conversation = nil
            regain = nil
            previews.removeAll()
            warm.removeAll()
            canPreview = false
            focusedThread = nil
            canSetFocus = false
            supportsCalls = false
            supportsGroupCalls = false
            supportsGroupMedia = false
            failures.removeAll()
            glances.removeAll()
            glanced.removeAll()
            jumping = nil
            left.removeAll()
            silentResults.removeAll()
            supportsGroups = false
            supportsGroupSearch = false
            supportsOwnerGroups = false
            changesGroups = false
            mutesGroups = false
            managesMembers = false
            groupRows.removeAll()
            pending.removeAll()
            loadLocal([:])
            profile = [:]
            list = [:]
            listSubscription = ""
            loadingChats = false
            chat = [:]
            join = [:]
            settings = [:]
            watchNearby(false)
            if frame.text("type") == "unavailable" {
                notice = Self.shut
            }
        case "snapshot":
            let data = frame.object("data")
            if glanced.contains(frame.text("subscription")) { return }
            if !glances.isEmpty, frame.text("subscription") != conversation, let chat = Self.previewed(frame), glances[chat] != nil { glances[chat]?.append(frame); return }
            switch frame.text("view") {
            case "profile": loadLocal(data); profile = data; Stickers.shared.belong(to:folderAccount); PushWake.shared.sync()
            case "details", "my_code", "compare", "add_contact": NotificationCenter.default.post(name: .conversationDetailsSnapshot, object: self, userInfo: frame)
            case "list":
                list = data
                listSubscription = frame.text("subscription")
                // Older libraries have no revision, so any change may concern the apps.
                let revision = data["plugins_revision"] as? Int
                var foldersDue = false
                if revision == nil || revision != pluginsRevision {
                    pluginsRevision = revision
                    if connections.contains(where:\.pending) { refreshConnections() }
                    refreshApps()
                    // A folder is in Chats while its app isn’t linked.
                    foldersDue = placesFolders
                }
                let folders = data["folders_revision"] as? Int
                if folders != foldersRevision {
                    foldersRevision = folders
                    foldersDue = foldersDue || folders != nil
                }
                if foldersDue { refreshFolders() }
                Stickers.shared.follow(data["stickers_revision"] as? Int)
                warmRows(data.rows("rows"))
                MuteTimes.shared.notice()
                PrivateNotifications.shared.deliver()
                PushWake.shared.sync()
            case "groups" where supportsGroups:
                groupRows = data.rows("groups").compactMap(GroupChat.row)
                MuteTimes.shared.notice()
                PrivateNotifications.shared.deliver()
            case "group_conversation" where supportsGroups:
                guard let data = GroupChat.snapshot(data), selected == data.text("conversation_id") else { return }
                arrived(data.withRows("items"),frame.text("subscription"))
            case "conversation_preview":
                let id = data.text("conversation_id")
                if warm[id] != nil { previews[id] = data }
                CallHistory.shared.learn(data)
                if !reading && selected == id && GroupChat.rawID(id) == nil { chat = data }
            case "join": join = data
            case "settings":
                settings = data
                reconcileRelay()
                PushWake.shared.permissionsChanged()
                PushWake.shared.sync()
            case "nearby" where nearbySession != nil: nearby = data
            case "conversation" where data.text("conversation_id") == selected:
                CallHistory.shared.learn(data)
                arrived(data.withRows("items"),frame.text("subscription"))
            default: break
            }
        case "call_changed": DirectCalls.shared.changed()
        case "reply":
            let id = frame.text("re")
            let failure = failures.removeValue(forKey: id)
            let done = pending.removeValue(forKey: id)
            let silent = silentResults.remove(id) != nil
            if frame.flag("ok") {
                let result = frame.object("result")
                done?(result)
                if !silent && !result.text("message").isEmpty { notice = result.text("message") }
            } else {
                let error = frame.object("error")
                if let failure { failure(error); return }
                notice = GroupChat.reason(error.text("code"))
                    ?? (error.text("message").isEmpty ? "SZ Chat couldn’t do that. Please try again." : error.text("message"))
            }
        default: break
        }
    }

    /// What is no longer shown. The library may have ended it already, for example after a request was accepted.
    private func forget(_ subscription: String) {
        call("unsubscribe", ["subscription": subscription], failure: { _ in }, done: nil)
    }

    // Read-only subscriptions never mark anything read. Bound memory and keep room for active views.
    func warmRows(_ rows: [JSON]) {
        // The chat list comes first, also on the screen.
        guard canPreview, chatsReady else { return }
        let eligible = rows.filter { !$0.flag("blocked") && !$0.text("conversation_id").isEmpty }
        let keys = local.ordered(eligible.map { $0.text("conversation_id") }, archive: false)
        let top = Set(keys.prefix(6))
        for (id, key) in warm where !top.contains(id) {
            if !key.isEmpty { forget(key) }
            warm.removeValue(forKey: id)
            previews.removeValue(forKey: id)
        }
        for id in top where warm[id] == nil {
            warm[id] = ""
            call("subscribe", ["view": "conversation_preview", "params": ["conversation_id": id]],
                 failure: { [weak self] _ in self?.warm.removeValue(forKey: id) }) { [weak self] result in
                guard let self else { return }
                let key = result.text("subscription")
                if self.warm[id] != nil { self.warm[id] = key }
                else { self.forget(key) }
            }
        }
    }

    func visibleChat(_ id: String) -> JSON {
        if chat.text("conversation_id") == id { return chat }
        if let preview = previews[id] { return preview }
        guard let row = (groupRows + list.rows("rows")).first(where: { $0.text("conversation_id") == id }) else { return [:] }
        let route = row.object("route")
        let header: JSON = ["title":row.text("title"), "route":route,
                            "subtitle":GroupChat.rawID(id) == nil ? route.text("label") : row.text("group_summary")]
        let writable = LinkedChat.outside(id) ? row.flag("can_send") : !row.text("drop_label").isEmpty
        return ["header":header, "composer":["visible":writable, "enabled":writable]]
    }

    /// The screen that shows the open chat. iOS can build it again before the first one is gone.
    private var shownBy: UUID?
    /// Counts how often all open pages made room for another chat, and at which count the open chat’s screen was made.
    var path = 0
    private var shownPath = 0
    /// An older screen that appeared meanwhile. It gets its chat back if it is still there afterwards.
    private var waiting: (screen: UUID, open: () -> Void)?

    /// False when only a page about the chat was opened, not its messages. They stay unread.
    private var reading = true
    /// Only what isn’t done yet is shown in a channel.
    private var onlyOpen = false
    /// A page lies over the messages.
    private var covered = false

    /// Without effect once another chat was opened.
    @discardableResult func cover(_ id: String, _ on: Bool, by screen: UUID) -> Bool {
        guard selected == id, screen == shownBy else { return false }
        covered = on
        publishFocus()
        return true
    }

    /// `open` leaves out what is marked as done in a channel.
    func open(_ id: String, at message: String? = nil, by screen: UUID? = nil, since path: Int = 0, reading: Bool = true, open onlyOpen: Bool = false) {
        if let screen, screen != shownBy, path < shownPath, selected != nil {
            // It appears once more while it makes room for the chat that is open now.
            waiting = (screen, { [weak self] in self?.open(id, at: message, by: screen, since: path, reading: reading, open: onlyOpen) })
            return
        }
        let held = AppLock.shared.locked
        regain = nil
        if reading && !held { PrivateNotifications.shared.clear(id); unmark(id) }
        jumping = nil
        if selected == id {
            // Keep the previous page on screen while the helper locates a hit.
            if ready, let conversation { forget(conversation) }
            selection = UUID()
            conversation = nil
            chat.removeValue(forKey: "highlight_item_id")
        } else if let selected {
            close(selected)
        }
        if let screen {
            shownBy = screen
            shownPath = path
            waiting = nil
            covered = false
        }
        selected = id
        self.reading = reading
        self.onlyOpen = onlyOpen
        if !reading && chat.isEmpty, let preview = previews[id] { chat = preview }
        // After the chat itself, so that the chat doesn’t wait for it.
        defer { publishFocus() }
        let request = selection
        if ready && !held {
            var fields: JSON = ["conversation_id": id]
            if let message { fields["message_id"] = message }
            if onlyOpen { fields["open"] = true }
            var intent = "open_conversation"
            if let raw = GroupChat.rawID(id) {
                guard supportsGroups else { return }
                intent = "subscribe"
                fields = ["view":"group_conversation", "params":HistorySearch.groupParams(group: raw, message: message)]
            } else if !reading {
                guard canPreview else { return }
                intent = "subscribe"
                fields = ["view":"conversation_preview", "params":["conversation_id":id]]
            }
            call(intent, fields, failure: { [weak self] error in
                guard let self, self.selection == request else { return }
                // The page says itself what is missing.
                guard reading else { return }
                if message != nil {
                    self.open(id)
                    self.notice = "Message unavailable"
                } else {
                    self.notice = GroupChat.reason(error.text("code")) ?? "Couldn’t open this chat."
                }
            }) { [weak self] result in
                if self?.selection != request && self?.conversation != result.text("subscription") {
                    self?.forget(result.text("subscription"))
                } else if !reading { self?.conversation = result.text("subscription").nonempty }
            }
        }
    }

    /// On the way to a message of the open chat. Until its part of the chat is there, the one on screen stays.
    private struct Jump { let id = UUID(); let from: String? }
    private var jumping: Jump?
    /// The one whose page was taken last.
    private var landed: UUID?
    /// Pages that were given up. What still comes from them is late.
    private var left = [String]()

    /// [anew]: the page on screen leaves some messages out, so it can’t stay.
    func jump(_ id: String, to message: String, anew: Bool = false) {
        guard jumping == nil else { return }
        guard selected == id, reading, ready, let conversation, !AppLock.shared.locked else { open(id,at:message); return }
        if anew {
            left = left.suffix(7) + [conversation]
            open(id,at:message)
            jumping = Jump(from:nil)
            return
        }
        let jump = Jump(from:conversation)
        jumping = jump
        var fields: JSON = ["conversation_id":id,"message_id":message], intent = "open_conversation"
        if let raw = GroupChat.rawID(id) {
            intent = "subscribe"
            fields = ["view":"group_conversation","params":HistorySearch.groupParams(group:raw,message:message)]
        }
        call(intent,fields,showResultMessage:false,failure:{ [weak self] error in
            guard let self, jumping?.id == jump.id else { return }
            jumping = nil
            notice = error.text("code") == "not_found" ? "Message unavailable" : "Couldn’t open this message. Try again."
        }) { [weak self] result in
            guard let self, let page = result.text("subscription").nonempty else { return }
            guard jumping?.id != jump.id, landed != jump.id, !left.contains(page) else { return }
            // Given up on the way. Its page comes before this answer and may have been taken for another one.
            if self.conversation == page { self.conversation = nil }
            leave(page)
        }
    }

    private func leave(_ page: String) {
        forget(page)
        left = left.suffix(7) + [page]
    }

    private func arrived(_ data: JSON, _ page: String) {
        // Under the lock no chat is held open.
        guard !AppLock.shared.locked, !left.contains(page) else { return }
        guard let jump = jumping, page != jump.from else { conversation = page; show(data); return }
        jumping = nil
        // In a channel it can be named after the first version of the message.
        let found = !data.text("highlight_item_id").isEmpty
        if !found { notice = "Message unavailable" }
        guard let from = jump.from else { conversation = page; show(data); return }
        landed = jump.id
        guard found else { leave(page); return }
        leave(from)
        regain = nil
        conversation = page
        // Also where the last jump led to the same message.
        chat.removeValue(forKey:"highlight_item_id")
        DispatchQueue.main.async { [weak self] in
            guard let self, conversation == page else { return }
            // Not before its messages are there, or the one that was marked last would light up once more.
            selection = UUID()
            show(data)
        }
    }

    /// A chat that leaves the screen late must not close the one opened after it.
    func close(_ id: String, by screen: UUID? = nil) {
        if let screen, waiting?.screen == screen { waiting = nil }
        guard selected == id, screen == nil || screen == shownBy else { return }
        if ready, let conversation { forget(conversation) }
        selection = UUID()
        selected = nil
        jumping = nil
        reading = true
        covered = false
        publishFocus()
        conversation = nil
        chat = [:]
        waiting?.open()
    }

    /// Whether older messages of this chat can be asked for. Not while only its preview is shown.
    func reaches(_ id: String) -> Bool { reading && conversation != nil && chat.text("conversation_id") == id }

    func earlier(failed: (() -> Void)? = nil) {
        guard let conversation else { failed?(); return }
        call("load_earlier", ["subscription": conversation], showResultMessage: failed == nil, failure: failed.map { failed in { _ in failed() } }, done: nil)
    }

    func send(_ media: [PendingMedia], to conversation: String) {
        guard let first = media.first else { return }
        guard ready, chat.text("conversation_id") == conversation, chat.object("composer").flag("enabled"),
              ChatFeatures(chat, id: conversation).attach else { notice = "This conversation is unavailable."; return }
        do {
            let files = try media.map { item -> JSON in
                let target = try item.commit()
                return ["path":target.path, "display_name":target.lastPathComponent]
            }
            DispatchQueue.global(qos: .userInitiated).async {
                let ready = files.map(SmallPicture.added)
                DispatchQueue.main.async { self.sendFiles(ready, to: conversation, token: first.id.uuidString) }
            }
        } catch { notice = "This attachment could not be saved." }
    }

    /// Files that were chosen as such.
    func attach(_ urls: [URL], to conversation: String) {
        copyOut(urls) { files in
            guard let files else { self.notice = "The selected files could not be copied."; return }
            self.sendFiles(files, to: conversation, token: UUID().uuidString, photos: .file)
        }
    }

    /// The small pictures are read during the call and not needed after it.
    func sendFiles(_ files: [JSON], to conversation: String, token: String, photos: LinkedPhoto.Way = .smaller,
                   failure: ((JSON) -> Void)? = nil, done: (() -> Void)? = nil) {
        ChannelChat.fitting(files, for: conversation, photos: photos) { files in
            guard let files else {
                if let failure { failure([:]) } else { self.notice = ChannelChat.unreadable }
                return
            }
            func tidy() { ChannelChat.tidy(files, for: conversation) }
            self.call("send_files", ["conversation_id": conversation, "files": files, "client_token": token],
                      showResultMessage: failure == nil, failure: { error in
                tidy()
                if let failure { failure(error) }
                else {
                    self.notice = ChannelChat.reason(error.text("code"), in: conversation) ?? GroupChat.reason(error.text("code"))
                        ?? error.text("message").nonempty ?? "Couldn’t send. Try again."
                }
            }) { _ in
                tidy()
                done?()
            }
        }
    }

    /// Files are sent from a copy of their own, which stays while they are on their way.
    func copyOut(_ urls: [URL], done: @escaping ([JSON]?) -> Void) {
        DispatchQueue.global(qos: .userInitiated).async {
            let fm = FileManager.default
            let copied = try? { () throws -> [JSON] in
                let root = try fm.url(for: .applicationSupportDirectory, in: .userDomainMask, appropriateFor: nil,
                                      create: true).appendingPathComponent("Friends/" + PrivateMedia.outgoing, isDirectory: true)
                var files: [JSON] = []
                for source in urls.prefix(100) {
                    let scoped = source.startAccessingSecurityScopedResource()
                    defer { if scoped { source.stopAccessingSecurityScopedResource() } }
                    let attrs = try source.resourceValues(forKeys: [.isRegularFileKey, .isSymbolicLinkKey])
                    guard attrs.isRegularFile == true, attrs.isSymbolicLink != true else { throw CocoaError(.fileReadUnsupportedScheme) }
                    let name = plainFileName(source.lastPathComponent)
                    let folder = root.appendingPathComponent(UUID().uuidString)
                    try fm.createDirectory(at: folder, withIntermediateDirectories: true)
                    let target = folder.appendingPathComponent(name)
                    try fm.copyItem(at: source, to: target)
                    PrivateMedia.keepReadable(target)
                    files.append(SmallPicture.added(["path": target.path, "display_name": name]))
                }
                return files
            }()
            DispatchQueue.main.async { done(copied) }
        }
    }
}
