import SwiftUI
import UIKit
import VisionKit

extension Notification.Name {
    static let conversationDetailsSnapshot = Notification.Name("SZChat.conversationDetailsSnapshot")
}

struct ConversationDetails: View {
    let id: String
    let message: () -> Void
    let onRemoved: () -> Void
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss
    @State private var session: UUID?
    @State private var subscription = ""
    @State private var staged: [String: JSON] = [:]
    @State private var details: JSON = [:]
    @State private var error: String?
    @State private var busy = false
    @State private var slow = false
    /// The code was replaced while the person compared the one before it.
    @State private var codeReplaced = false
    @State private var codeIsNew = false
    @State private var confirmation: ContactCommand?
    @State private var scanning = false
    @State private var comparing = false

    private var row: JSON { core.list.rows("rows").first { $0.text("conversation_id") == id } ?? [:] }
    private var request: JSON { core.visibleChat(id).object("request") }
    private var title: String {
        [details.text("title"), row.text("title")].first { !$0.isEmpty } ?? "Contact"
    }
    private var requestActions: [ContactCommand] { request.rows("actions").compactMap(ContactCommand.init) }
    private var verification: JSON { details.object("verification") }
    private var keyChange: JSON { details.object("key_change") }
    private var keyActions: [ContactCommand] { keyChange.rows("actions").compactMap { ContactCommand($0,code:code) } }
    /// Of the key the actions beside it are about, also while a change of key waits.
    private var code: String { verification.text("comparison_code") }
    private var codeInWarning: Bool { !keyChange.isEmpty && !code.isEmpty }
    private var contactActions: [ContactCommand] {
        let repeatedBlock = !keyChange.isEmpty || requestActions.contains { $0.id == "block" }
        return details.rows("actions").compactMap(ContactCommand.init).filter { $0.id != "block" || !repeatedBlock }
    }

    var body: some View {
        List {
            // Before everything else, with the code its text asks to compare.
            if !keyChange.isEmpty {
                Section {
                    Text(verbatim: keyChange.text("title")).font(.headline).foregroundStyle(.red)
                    note(keyChange.text("body"))
                    if codeInWarning { codeAndAnswer }
                    ForEach(keyActions) { actionButton($0) }
                    if codeInWarning {
                        verificationBody
                        waysToCheck
                    }
                }
            }
            Section {
                let avatar = details.object("avatar").isEmpty ? row.object("avatar") : details.object("avatar")
                let route = details.object("route").isEmpty ? row.object("route") : details.object("route")
                VStack(spacing: 10) {
                    PersonPicture(avatar: avatar, name: title)
                    Text(name:title).font(.title.weight(.medium)).multilineTextAlignment(.center)
                    // Its place stays when there is nothing to say yet, so the buttons don’t move.
                    HStack(spacing: 5) {
                        RouteBadge(route)
                        Text(verbatim: route.text("label").nonempty ?? " ").foregroundStyle(.secondary)
                    }
                    .font(.subheadline)
                    .accessibilityHidden(route.text("label").isEmpty)
                    InfoActions(mute: row.isEmpty ? nil : id, before: row) {
                        Button(action: message) { Label("Message", systemImage: "bubble.left").shown() }
                        if core.supportsCalls && ChatState.canForward(row, from: "") {
                            Button { DirectCalls.shared.start(id) } label: {
                                Label("Call", systemImage: "phone").shown()
                            }
                            Button { DirectCalls.shared.startVideo(id) } label: { Label("Video", systemImage: "video").shown() }
                        }
                    }
                }
                .infoHeader()
            }

            if let error {
                Section {
                    Text(verbatim: error).foregroundStyle(.secondary)
                    if details.isEmpty { Button(words:"Try again") { watch() }.disabled(!core.ready) }
                }
            } else if details.isEmpty {
                // Usually it is there before the page has slid in.
                if slow { Section { ProgressView("Loading contact info") } }
            }

            SharedMediaRow(chat:id,title:title)
            TranslateChat(id:id)
            let handle = details.text("friends_id")
            if !handle.isEmpty {
                Section(words:"Friends ID") {
                    CopyRow(value: handle.hasPrefix("@") ? handle : "@" + handle)
                    if details.flag("id_confirmed") && !details.text("id_confirmed_label").isEmpty {
                        note(details.text("id_confirmed_label"))
                    }
                }
            }

            if !request.isEmpty {
                Section {
                    note(request.text("subtitle"))
                    note(request.text("code_prompt"))
                    comparisonCode(request.text("comparison_code"))
                    note(request.text("footnote"))
                    ForEach(requestActions) { actionButton($0) }
                } header: { Text(verbatim: request.text("title")) }
            }

            if !verification.isEmpty && !codeInWarning {
                Section(words:"Verification") {
                    Text(verbatim: verification.text("label"))
                    verificationBody
                    codeAndAnswer
                    waysToCheck
                }
            }
            let autoAccept = details.object("auto_accept")
            if autoAccept.flag("available") {
                Section {
                    Toggle(isOn: Binding(get: { autoAccept.flag("enabled") }, set: {
                        run("set_auto_accept", ["conversation_id": id, "enabled": $0])
                    })) { Text(verbatim: autoAccept.text("title")) }
                    .disabled(busy || !core.ready)
                } footer: { note(autoAccept.text("body")) }
            }
            let received = details.object("received").text("label")
            if !received.isEmpty { Section { Text(verbatim: received) } }
            if !contactActions.isEmpty {
                Section { ForEach(contactActions) { actionButton($0) } }
            }
        }
        .screen("Contact info")
        .navigationBarTitleDisplayMode(.inline)
        .onReceive(NotificationCenter.default.publisher(for: .conversationDetailsSnapshot, object: core)) { notice in
            guard session != nil, let frame = notice.userInfo as? JSON else { return }
            let key = frame.text("subscription")
            let snapshot = frame.object("data")
            guard snapshot.text("conversation_id") == id, !key.isEmpty else { return }
            if key == subscription { details = snapshot }
            else if subscription.isEmpty { staged[key] = snapshot }
        }
        .onAppear { watch() }
        // Below the chat the page stays as it was left.
        .onDisappear { unwatch(keeping:true) }
        .task {
            slow = false
            try? await Task.sleep(for:.milliseconds(700))
            slow = !Task.isCancelled
        }
        .onChange(of: core.ready) { _, ready in if ready { watch() } else { unwatch() } }
        // A tap meant for the code before must not confirm the one that took its place.
        .onChange(of: code) { old, new in
            guard !old.isEmpty, old.count == new.count else { return }
            codeReplaced = true
            codeIsNew = true
            if confirmation?.code.isEmpty == false { confirmation = nil }
        }
        .task(id: code) {
            try? await Task.sleep(for:.seconds(2))
            if !Task.isCancelled { codeIsNew = false }
        }
        .navigationDestination(isPresented:$comparing) { CompareWords(id:id) }
        .coveredSheet(isPresented:$scanning) { Scanner(friend:(id,title)) }
        .asksAboutScan(verification.object("question"),here:session != nil && !scanning && confirmation == nil)
        .coveredSheet(item: $confirmation) { command in
            ContactConfirmation(command: command, title: title) { deleteHistory in
                perform(command, deleteHistory: deleteHistory)
            }
        }
    }

    @ViewBuilder private func note(_ text: String) -> some View {
        if !text.isEmpty { Text(verbatim: text).font(.subheadline).foregroundStyle(.secondary) }
    }

    @ViewBuilder private var verificationBody: some View {
        let text = verification.text("body")
        if verification.flag("warning") && !text.isEmpty {
            Label { Text(verbatim: text) } icon: { Image(systemName:"exclamationmark.triangle.fill").shown() }.foregroundStyle(.red)
        } else { note(text) }
    }

    @ViewBuilder private var waysToCheck: some View {
        if verification.flag("scan") && DataScannerViewController.isSupported {
            Button { scanning = true } label: { Label("Scan QR code",systemImage:"qrcode.viewfinder").shown() }.disabled(!core.ready)
        }
        if verification.flag("compare") {
            Button { comparing = true } label: { Label("Compare",systemImage:"person.2").shown() }.disabled(!core.ready)
        }
    }

    @ViewBuilder private var codeAndAnswer: some View {
        if codeReplaced && !code.isEmpty { Words("The code has changed. Compare the new one.").foregroundStyle(.red) }
        comparisonCode(code,spoken:verification.text("comparison_code_accessibility_label"))
        if let action = ContactCommand(verification.object("action"),code:code) { actionButton(action) }
    }

    /// Eight groups of digits stand in two rows, a short code in one.
    @ViewBuilder private func comparisonCode(_ code: String, spoken: String = "") -> some View {
        if !code.isEmpty {
            let groups = code.split(separator: " ")
            let rows = groups.count == 8 ? [groups.prefix(4), groups.suffix(4)].map { $0.joined(separator: " ") } : [code]
            VStack(alignment: .leading, spacing: 4) {
                ForEach(rows.indices, id: \.self) {
                    Text(verbatim: rows[$0]).font(.title2.monospacedDigit()).lineLimit(1).minimumScaleFactor(0.4)
                }
            }
            .accessibilityElement(children: .ignore).accessibilityLabel(Text(verbatim: spoken.nonempty ?? code))
        }
    }

    private func actionButton(_ command: ContactCommand) -> some View {
        Button(role: command.destructive ? .destructive : nil) {
            if command.requiresConfirmation { confirmation = command }
            else { perform(command, deleteHistory: false) }
        } label: {
            VStack(alignment: .leading, spacing: 4) {
                if command.plain { Text(verbatim: command.label).foregroundStyle(Color.primary) }
                else { Text(verbatim: command.label) }
                note(command.data.text("note"))
            }
        }
        .disabled(!core.ready || busy || codeIsNew && !command.code.isEmpty)
    }

    private func watch() {
        guard core.ready, session == nil else { return }
        error = nil
        let owner = UUID()
        session = owner
        core.call("subscribe", ["view": "details", "params": ["conversation_id": id]], failure: { _ in
            guard session == owner else { return }
            session = nil
            staged.removeAll()
            error = "Couldn’t load contact info."
        }) { reply in
            let key = reply.text("subscription")
            guard session == owner else {
                if core.ready, !key.isEmpty { core.call("unsubscribe", ["subscription": key]) }
                return
            }
            guard !key.isEmpty else {
                session = nil
                staged.removeAll()
                error = "Couldn’t load contact info."
                return
            }
            subscription = key
            details = staged.removeValue(forKey: key) ?? details
            staged.removeAll()
        }
    }

    private func unwatch(keeping: Bool = false) {
        session = nil
        if core.ready, !subscription.isEmpty { core.call("unsubscribe", ["subscription": subscription]) }
        subscription = ""
        if !keeping { details = [:] }
        staged.removeAll()
    }

    private func perform(_ command: ContactCommand, deleteHistory: Bool) {
        let offered = contactActions + requestActions + keyActions + [ContactCommand(verification.object("action"),code:code)].compactMap { $0 }
        guard offered.contains(where: { NSDictionary(dictionary: $0.data).isEqual(to: command.data) }) else {
            error = "This action is no longer available."
            return
        }
        var fields: JSON = ["conversation_id": id]
        if deleteHistory && command.canRemoveHistory { fields["delete_history"] = true }
        // The code that was on screen at the tap, not one that came since.
        if !command.code.isEmpty { fields["comparison_code"] = command.code }
        run(command.id, fields) {
            if ["remove_friend", "decline_request", "cancel_request"].contains(command.id) {
                onRemoved()
                dismiss()
            } else if command.id == "accept_request" { dismiss() }
        }
    }

    private func run(_ action: String, _ fields: JSON, done: @escaping () -> Void = {}) {
        guard core.ready, !busy else { return }
        busy = true
        error = nil
        codeReplaced = false
        core.call(action, fields, failure: { reply in
            busy = false
            if reply.text("code") == "stale" && reply.text("field") == "comparison_code" { codeReplaced = true; return }
            error = reply.text("message").isEmpty ? "Couldn’t complete that action." : reply.text("message")
        }) { _ in
            busy = false
            done()
        }
    }
}

private struct ContactCommand: Identifiable {
    let id: String
    let data: JSON
    /// The code beside the button, for the actions that trust a key.
    let code: String
    var label: String { data.text("label") }
    var confirm: JSON { data.object("confirm") }
    var destructive: Bool { data.text("style") == "destructive" || confirm.flag("destructive") }
    var requiresConfirmation: Bool { destructive || !confirm.isEmpty || !data.object("arm").isEmpty || id == "accept_key_change" }
    /// Going on with a new key on nothing but trust doesn’t stand out.
    var plain: Bool { id == "accept_key_change" && data.text("style") == "secondary" }
    var canRemoveHistory: Bool { id == "remove_friend" && confirm.object("option").text("field") == "delete_history" }

    init?(_ data: JSON) { self.init(data,code:"") }

    init?(_ data: JSON, code: String) {
        let id = data.text("action")
        guard ["accept_request", "decline_request", "cancel_request", "mark_verified", "accept_key_change",
               "delete_history", "remove_friend", "block", "unblock"].contains(id), !data.text("label").isEmpty else { return nil }
        self.id = id
        self.data = data
        self.code = ["mark_verified", "accept_key_change"].contains(id) ? code : ""
    }
}

private struct ContactConfirmation: View {
    let command: ContactCommand
    let title: String
    let perform: (Bool) -> Void
    @State private var deleteHistory = false
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var phase

    var body: some View {
        NavigationStack {
            List {
                Section {
                    let body = [command.confirm.text("body"), command.data.text("note")].first { !$0.isEmpty }
                    Text(verbatim: body ?? fallbackMessage)
                    if command.canRemoveHistory {
                        Toggle(isOn: $deleteHistory) { Text(verbatim: command.confirm.object("option").text("label")) }
                    }
                }
                Section {
                    Button(role: command.destructive ? .destructive : nil) {
                        dismiss()
                        perform(deleteHistory)
                    } label: {
                        Text(verbatim: command.confirm.text("confirm_label").isEmpty
                             ? command.label : command.confirm.text("confirm_label"))
                    }
                }
            }
            .screen("Contact action",title:command.confirm.text("title").isEmpty ? command.label : command.confirm.text("title"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { Button(words:"Cancel") { dismiss() } }
        }
        .overlay { if phase != .active { Color(uiColor: .systemBackground).ignoresSafeArea() } }
    }

    private var fallbackMessage: String {
        switch command.id {
        case "accept_key_change": return "If this isn’t \(title), somebody else will read what you write."
        case "block": return "Block messages and calls from \(title)?"
        default: return command.label
        }
    }
}

@MainActor
final class HistorySearchModel: ObservableObject {
    @Published private(set) var page = HistorySearch(conversation: nil, query: "", paged: false)

    func update(_ query: String, in conversation: String?, core: Friends) async {
        page = HistorySearch(conversation: conversation, query: "", paged: false)
        guard !query.isEmpty, core.ready else { return }
        do { try await Task.sleep(for: .milliseconds(240)) } catch { return }
        guard !Task.isCancelled else { return }
        page = HistorySearch(conversation: conversation, query: query, paged: core.supportsGroupSearch)
        fetchPage(core)
    }

    func fetchPage(_ core: Friends) {
        guard let (token, fields) = page.begin() else { return }
        core.call("search_messages", fields, failure: { [weak self] _ in
            self?.page.finish(token, reply: nil)
        }) { [weak self] result in
            self?.page.finish(token, reply: result)
        }
    }
}

struct ConversationSearch: View {
    let id: String
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var phase
    @State private var query = ""
    @StateObject private var history = HistorySearchModel()

    var body: some View {
        NavigationStack {
            List {
                HistoryResults(model: history, conversation: id)
            }
            .task(id: query) { await history.update(query, in: id, core: core) }
            .screen("Search this chat")
            .searchable(text: $query, placement: .navigationBarDrawer(displayMode: .always),
                        prompt: GroupChat.rawID(id) == nil ? "Messages and files" : "Messages")
            .autocorrectionDisabled()
            .toolbar { Button(words:"Done") { dismiss() } }
        }
        .overlay { if phase != .active { Color(uiColor: .systemBackground).ignoresSafeArea() } }
        .onChange(of: core.ready) { _, ready in if !ready { dismiss() } }
        .onChange(of: core.notice) { _, value in if value != nil { dismiss() } }
    }
}

extension HistorySearch {
    func shown(_ core: Friends, archivedOnly: Bool, includes: (String) -> Bool) -> [Hit] {
        let hidden = core.carrierIDs
        return results.filter {
            core.appsReady && !hidden.contains($0.id.conversation) &&
            core.shows($0.id.conversation) &&
            (!archivedOnly || core.local.archived.contains($0.id.conversation)) && includes($0.id.conversation)
        }
    }
}

struct HistoryResults: View {
    @ObservedObject var model: HistorySearchModel
    var conversation: String? = nil
    var archivedOnly = false
    /// The chats of the list being searched.
    var includes: (String) -> Bool = { _ in true }
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss

    private func excerpt(_ hit: HistorySearch.Hit) -> Text {
        let pieces = hit.excerpt.map { ($0.text("text"),$0.flag("match")) }
        var text = AttributedString()
        for segment in MessageWords.excerpt(pieces) {
            var part = AttributedString(segment.text)
            if segment.match {
                part.inlinePresentationIntent = .stronglyEmphasized
                part.foregroundColor = .accentColor
            }
            text += part
        }
        return Text(text).accessibilityLabel(Text(verbatim:MessageWords.excerpt(pieces,as:MessageWords.covered).map(\.text).joined()))
    }

    private func row(_ hit: HistorySearch.Hit) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            if conversation == nil {
                HStack(spacing:6) {
                    Text(name:hit.title).font(.headline).lineLimit(1)
                    if let app = core.linkedApps.first(where:{ LinkedChat.inApp(hit.id.conversation,$0.id) }) {
                        AppIcon(name:app.name,size:18,icon:app.icon)
                    }
                }
            }
            Text(verbatim: hit.sender.isEmpty ? hit.time : hit.sender + " · " + hit.time)
                .font(.caption).foregroundStyle(.secondary)
            excerpt(hit).lineLimit(3).foregroundStyle(.primary)
        }
    }

    var body: some View {
        let search = model.page
        let hits = search.shown(core,archivedOnly:archivedOnly,includes:includes)
        Group {
            ForEach(hits) { hit in
                if let conversation {
                    Button {
                        guard core.chat.text("conversation_id") == conversation else { return }
                        dismiss()
                        core.open(conversation, at: hit.id.message)
                    } label: { row(hit) }
                } else {
                    NavigationLink(value: hit.id) { row(hit) }
                }
            }
            if let problem = search.problem {
                Text(problem).foregroundStyle(.secondary)
                if search.query.utf16.count <= 200 { Button(words:"Try again") { model.fetchPage(core) } }
            } else if search.more {
                Button(words:"More results") { model.fetchPage(core) }.disabled(search.pending != nil)
            } else if hits.isEmpty && !search.query.isEmpty {
                if search.pending != nil { ProgressView() }
                else { Words("No matching messages").foregroundStyle(.secondary) }
            }
        }
    }
}

struct MessageInfoSheet: View {
    let request: MessageInfo.Request
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var phase
    @State private var details: MessageInfo?
    @State private var pending = false
    @State private var failed = false

    var body: some View {
        NavigationStack {
            Form {
                if let details {
                    Section {
                        LabeledContent(details.forwarded ? "Final link" : "Route", value: details.route)
                        LabeledContent("Hops", value: details.hops.map(String.init) ?? "Unknown")
                    } footer: {
                        if core.settings.object("mesh").flag("debug") {
                            Words("Message info excludes names and addresses.")
                        }
                    }
                } else if failed {
                    Words("Message info unavailable")
                    Button(words:"Try again") { fetch() }
                } else if pending {
                    ProgressView().accessibilityLabel("Loading message info")
                }
            }
            .screen("Message info")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { Button(words:"Done") { dismiss() } }
        }
        .overlay { if phase != .active { Color(uiColor: .systemBackground).ignoresSafeArea() } }
        .presentationDetents([.medium, .large])
        .onAppear { fetch() }
        .onChange(of: core.chat.text("conversation_id")) { _, next in
            if next != request.conversation { dismiss() }
        }
    }

    private func fetch() {
        guard !pending else { return }
        guard core.supportsMesh, core.chat.text("conversation_id") == request.conversation else {
            dismiss()
            return
        }
        pending = true
        failed = false
        core.call("message_info", request.fields, showResultMessage: false, failure: { _ in
            pending = false
            failed = true
        }) {
            pending = false
            details = MessageInfo($0)
        }
    }
}
