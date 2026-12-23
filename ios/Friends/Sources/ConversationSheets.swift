import SwiftUI
import UIKit

extension Notification.Name {
    static let conversationDetailsSnapshot = Notification.Name("SZChat.conversationDetailsSnapshot")
}

struct ConversationDetails: View {
    let id: String
    let onRemoved: () -> Void
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var phase
    @State private var session: UUID?
    @State private var subscription = ""
    @State private var staged: [String: JSON] = [:]
    @State private var details: JSON = [:]
    @State private var error: String?
    @State private var busy = false
    @State private var confirmation: ContactCommand?

    private var row: JSON { core.list.rows("rows").first { $0.text("conversation_id") == id } ?? [:] }
    private var request: JSON { core.visibleChat(id).object("request") }
    private var title: String {
        [details.text("title"), row.text("title")].first { !$0.isEmpty } ?? "Contact"
    }
    private var requestActions: [ContactCommand] { request.rows("actions").compactMap(ContactCommand.init) }
    private var verification: JSON { details.object("verification") }
    private var keyChange: JSON { details.object("key_change") }
    private var keyActions: [ContactCommand] { keyChange.rows("actions").compactMap(ContactCommand.init) }
    private var contactActions: [ContactCommand] {
        let repeatedBlock = !keyChange.isEmpty || requestActions.contains { $0.id == "block" }
        return details.rows("actions").compactMap(ContactCommand.init).filter { $0.id != "block" || !repeatedBlock }
    }

    var body: some View {
        NavigationStack {
            List {
                Section {
                    let avatar = details.object("avatar").isEmpty ? row.object("avatar") : details.object("avatar")
                    let route = details.object("route").isEmpty ? row.object("route") : details.object("route")
                    VStack(spacing: 10) {
                        Avatar(row: ["conversation_id": id, "avatar": avatar])
                            .scaleEffect(1.35).frame(width: 72, height: 72)
                        Text(verbatim: title).font(.title2.bold()).multilineTextAlignment(.center)
                        if !route.text("label").isEmpty {
                            HStack(spacing: 5) {
                                RouteBadge(route)
                                Text(verbatim: route.text("label")).foregroundStyle(.secondary)
                            }
                            .font(.subheadline)
                        }
                        HStack(spacing: 20) {
                            Button { dismiss() } label: { Label("Message", systemImage: "bubble.left") }
                            if core.supportsCalls && ChatState.canForward(row, from: "") {
                                Button { dismiss(); DirectCalls.shared.start(id) } label: {
                                    Label("Call", systemImage: "phone")
                                }
                            }
                        }
                        .buttonStyle(.borderless)
                    }
                    .frame(maxWidth: .infinity).padding(.vertical, 8)
                }

                if let error {
                    Section {
                        Text(verbatim: error).foregroundStyle(.secondary)
                        if details.isEmpty { Button("Try again") { watch() }.disabled(!core.ready) }
                    }
                } else if details.isEmpty {
                    Section { ProgressView("Loading contact info") }
                }

                let handle = details.text("friends_id")
                if !handle.isEmpty {
                    Section("Friends ID") {
                        Text(verbatim: handle.hasPrefix("@") ? handle : "@" + handle)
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

                if !keyChange.isEmpty {
                    Section {
                        note(keyChange.text("body"))
                        ForEach(keyActions) { actionButton($0) }
                    } header: { Text(verbatim: keyChange.text("title")).foregroundStyle(.red) }
                }
                if !verification.isEmpty {
                    Section("Verification") {
                        Text(verbatim: verification.text("label"))
                        note(verification.text("body"))
                        comparisonCode(verification.text("comparison_code"))
                        if let action = ContactCommand(verification.object("action")) { actionButton(action) }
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
            .navigationTitle("Contact info")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { Button("Done") { dismiss() } }
        }
        .privacySensitive()
        .overlay { if phase != .active { Color(uiColor: .systemBackground).ignoresSafeArea() } }
        .onReceive(NotificationCenter.default.publisher(for: .conversationDetailsSnapshot, object: core)) { notice in
            guard session != nil, let frame = notice.userInfo as? JSON else { return }
            let key = frame.text("subscription")
            let snapshot = frame.object("data")
            guard snapshot.text("conversation_id") == id, !key.isEmpty else { return }
            if key == subscription { details = snapshot }
            else if subscription.isEmpty { staged[key] = snapshot }
        }
        .onAppear { watch() }
        .onDisappear { unwatch() }
        .onChange(of: core.ready) { _, ready in if !ready { dismiss() } else { watch() } }
        .sheet(item: $confirmation) { command in
            ContactConfirmation(command: command, title: title) { deleteHistory in
                perform(command, deleteHistory: deleteHistory)
            }
        }
    }

    @ViewBuilder private func note(_ text: String) -> some View {
        if !text.isEmpty { Text(verbatim: text).font(.subheadline).foregroundStyle(.secondary) }
    }

    @ViewBuilder private func comparisonCode(_ code: String) -> some View {
        if !code.isEmpty { Text(verbatim: code).font(.title2.monospacedDigit()) }
    }

    private func actionButton(_ command: ContactCommand) -> some View {
        Button(role: command.destructive ? .destructive : nil) {
            if command.requiresConfirmation { confirmation = command }
            else { perform(command, deleteHistory: false) }
        } label: {
            VStack(alignment: .leading, spacing: 4) {
                Text(verbatim: command.label)
                note(command.data.text("note"))
            }
        }
        .disabled(!core.ready || busy)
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
            details = staged.removeValue(forKey: key) ?? [:]
            staged.removeAll()
        }
    }

    private func unwatch() {
        session = nil
        if core.ready, !subscription.isEmpty { core.call("unsubscribe", ["subscription": subscription]) }
        subscription = ""
        details = [:]
        staged.removeAll()
    }

    private func perform(_ command: ContactCommand, deleteHistory: Bool) {
        let offered = contactActions + requestActions + keyActions + [ContactCommand(verification.object("action"))].compactMap { $0 }
        guard offered.contains(where: { NSDictionary(dictionary: $0.data).isEqual(to: command.data) }) else {
            error = "This action is no longer available."
            return
        }
        var fields: JSON = ["conversation_id": id]
        if deleteHistory && command.canRemoveHistory { fields["delete_history"] = true }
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
        core.call(action, fields, failure: { reply in
            busy = false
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
    var label: String { data.text("label") }
    var confirm: JSON { data.object("confirm") }
    var destructive: Bool { data.text("style") == "destructive" || confirm.flag("destructive") }
    var requiresConfirmation: Bool { destructive || !confirm.isEmpty || !data.object("arm").isEmpty || id == "accept_key_change" }
    var canRemoveHistory: Bool { id == "remove_friend" && confirm.object("option").text("field") == "delete_history" }

    init?(_ data: JSON) {
        let id = data.text("action")
        guard ["accept_request", "decline_request", "cancel_request", "mark_verified", "accept_key_change",
               "delete_history", "remove_friend", "block", "unblock"].contains(id), !data.text("label").isEmpty else { return nil }
        self.id = id
        self.data = data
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
            .navigationTitle(command.confirm.text("title").isEmpty ? command.label : command.confirm.text("title"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { Button("Cancel") { dismiss() } }
        }
        .privacySensitive()
        .overlay { if phase != .active { Color(uiColor: .systemBackground).ignoresSafeArea() } }
    }

    private var fallbackMessage: String {
        switch command.id {
        case "accept_key_change": return "Accept the new identity key for \(title)?"
        case "block": return "Block messages and calls from \(title)?"
        default: return command.label
        }
    }
}

struct ForwardText: Identifiable {
    let id = UUID()
    let text: String
}

struct ForwardSheet: View {
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var phase
    let source: String
    let message: ForwardText
    @State private var target: JSON?
    @State private var query = ""

    private var people: [JSON] {
        core.list.rows("rows").filter {
            ChatState.canForward($0, from: source)
                && (query.isEmpty || $0.text("title").localizedCaseInsensitiveContains(query))
        }
    }

    private func confirm(_ recipient: JSON) {
        let id = recipient.text("conversation_id")
        guard core.chat.text("conversation_id") == source,
              let row = core.list.rows("rows").first(where: { $0.text("conversation_id") == id }),
              row.text("title") == recipient.text("title"), ChatState.canForward(row, from: source) else {
            dismiss()
            core.notice = "This friend is no longer available."
            return
        }
        dismiss()
        core.call("send_message", ["conversation_id": id, "text": message.text, "client_token": message.id.uuidString]) { _ in
            core.notice = "Forwarded to " + recipient.text("title")
        }
    }

    var body: some View {
        NavigationStack {
            List {
                Section("Message") { Text(verbatim: message.text).lineLimit(4) }
                Section("Friends") {
                    let contacts = people
                    if contacts.isEmpty { Text("No matching friends").foregroundStyle(.secondary) }
                    ForEach(contacts.indices, id: \.self) { index in
                        let row = contacts[index]
                        Button { target = row } label: {
                            HStack {
                                Avatar(row: row)
                                Text(verbatim: row.text("title")).foregroundStyle(.primary)
                                Spacer()
                                RouteBadge(row.object("route"))
                            }
                        }
                    }
                }
            }
            .searchable(text: $query, prompt: "Search friends")
            .autocorrectionDisabled()
            .navigationTitle("Forward message")
            .toolbar { Button("Cancel") { dismiss() } }
            .confirmationDialog("Forward this message?", isPresented: Binding(get: { target != nil }, set: { if !$0 { target = nil } }),
                                titleVisibility: .visible, presenting: target) { row in
                Button("Forward to " + row.text("title")) { confirm(row) }
                Button("Cancel", role: .cancel) {}
            }
        }
        .privacySensitive()
        .overlay { if phase != .active { Color(uiColor: .systemBackground).ignoresSafeArea() } }
        .onChange(of: core.ready) { _, ready in if !ready { dismiss() } }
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
            .navigationTitle("Search this chat")
            .searchable(text: $query, placement: .navigationBarDrawer(displayMode: .always),
                        prompt: GroupChat.rawID(id) == nil ? "Messages and files" : "Messages")
            .autocorrectionDisabled()
            .toolbar { Button("Done") { dismiss() } }
        }
        .privacySensitive()
        .overlay { if phase != .active { Color(uiColor: .systemBackground).ignoresSafeArea() } }
        .onChange(of: core.ready) { _, ready in if !ready { dismiss() } }
        .onChange(of: core.notice) { _, value in if value != nil { dismiss() } }
    }
}

struct HistoryResults: View {
    @ObservedObject var model: HistorySearchModel
    var conversation: String? = nil
    var archivedOnly = false
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss

    private func excerpt(_ hit: HistorySearch.Hit) -> AttributedString {
        var text = AttributedString()
        for segment in hit.excerpt {
            var part = AttributedString(segment.text("text"))
            if segment.flag("match") {
                part.inlinePresentationIntent = .stronglyEmphasized
                part.foregroundColor = .accentColor
            }
            text += part
        }
        return text
    }

    private func row(_ hit: HistorySearch.Hit) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            if conversation == nil {
                Text(verbatim: hit.title).font(.headline).lineLimit(1)
            }
            Text(verbatim: hit.sender + " · " + hit.time)
                .font(.caption).foregroundStyle(.secondary)
            Text(excerpt(hit)).lineLimit(3).foregroundStyle(.primary)
        }
    }

    var body: some View {
        let search = model.page
        let hits = search.results.filter { !archivedOnly || core.local.archived.contains($0.id.conversation) }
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
                if search.query.utf16.count <= 200 { Button("Try again") { model.fetchPage(core) } }
            } else if search.more {
                Button("More results") { model.fetchPage(core) }.disabled(search.pending != nil)
            } else if hits.isEmpty && !search.query.isEmpty {
                if search.pending != nil { ProgressView() }
                else { Text("No matching messages").foregroundStyle(.secondary) }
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
    @State private var failedOffset: Int?
    private var debug: Bool { core.settings.object("mesh").flag("debug") }

    var body: some View {
        NavigationStack {
            Form {
                if let details {
                    Section {
                        LabeledContent("Route") {
                            Text(verbatim: details.route)
                                .multilineTextAlignment(.trailing)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        LabeledContent("Hops", value: details.hops.map(String.init) ?? "Unknown")
                    }
                    if debug, let previous = details.previousOffset {
                        Button("Previous page") { fetch(previous) }.disabled(pending)
                    }
                    if debug && !details.nodes.isEmpty {
                        Section("Nodes") {
                            ForEach(details.nodes.indices, id: \.self) { index in
                                let node = details.nodes[index]
                                VStack(alignment: .leading, spacing: 4) {
                                    if !node.name.isEmpty { Text(verbatim: node.name).font(.headline) }
                                    if !node.address.isEmpty {
                                        Text(verbatim: node.displayAddress)
                                            .font(.footnote.monospaced()).fixedSize(horizontal: false, vertical: true)
                                            .accessibilityLabel(Text(verbatim: node.address))
                                    }
                                    if !node.info.isEmpty { Text(verbatim: node.info).foregroundStyle(.secondary) }
                                }
                            }
                        }
                    }
                    if debug, let next = details.nextOffset {
                        Button("More nodes") { fetch(next) }.disabled(pending)
                    }
                }
                if let failedOffset {
                    Text("Message info unavailable")
                    Button("Try again") { fetch(failedOffset) }
                } else if pending {
                    ProgressView().accessibilityLabel("Loading message info")
                }
            }
            .id(details?.offset ?? 0)
            .navigationTitle("Message info")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { Button("Done") { dismiss() } }
        }
        .privacySensitive()
        .overlay { if phase != .active { Color(uiColor: .systemBackground).ignoresSafeArea() } }
        .presentationDetents(debug ? [.large] : [.medium, .large])
        .onAppear { fetch() }
        .onChange(of: core.chat.text("conversation_id")) { _, next in
            if next != request.conversation { dismiss() }
        }
        .onChange(of: debug) { _, _ in dismiss() }
    }

    private func fetch(_ offset: Int = 0) {
        guard !pending else { return }
        guard (offset == 0 || debug), core.supportsMesh, core.chat.text("conversation_id") == request.conversation else {
            dismiss()
            return
        }
        pending = true
        failedOffset = nil
        var fields = request.fields
        fields["offset"] = offset
        core.call("message_info", fields, showResultMessage: false, failure: { _ in
            pending = false
            failedOffset = offset
        }) {
            pending = false
            details = MessageInfo($0, debug: debug, offset: offset)
        }
    }
}
