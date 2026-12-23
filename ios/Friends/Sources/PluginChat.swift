import SwiftUI

struct AppThreadRows: View {
    let app: LinkedApp
    let query: String
    @EnvironmentObject private var core: Friends
    @State private var rows = [AppThread]()
    @State private var more = false
    @State private var pending = false
    @State private var failed = false
    @State private var loaded = false
    @State private var offset = 0
    @State private var ticket = UUID()

    private func load(next: Bool = false) {
        let token = UUID()
        ticket = token
        let from = next ? offset : 0
        pending = true
        failed = false
        let account = core.folderAccount
        func finish(_ data: JSON) {
            guard ticket == token, account == core.folderAccount else { return }
            pending = false
            loaded = true
            guard let entries = data["threads"] as? [JSON] else { failed = true; return }
            var seen = Set(next ? rows.map(\.id) : [])
            let page = entries.compactMap { AppThread($0,app:app.id) }.filter { seen.insert($0.id).inserted }
            rows = (next ? rows : []) + page
            more = data.flag("more") && !entries.isEmpty
            offset = from + entries.count
        }
        core.call("plugin_threads",["app_id":app.id,"query":query,"offset":from],
                  showResultMessage:false,failure:{ _ in finish([:]) },done:finish)
    }

    var body: some View {
        Section {
            ForEach(rows) { thread in
                NavigationLink {
                    AppChat(app:app,thread:thread,query:thread.matched ? query : "")
                } label: {
                    HStack(spacing:12) {
                        Avatar(row:["avatar":["initials":String(thread.title.prefix(1)).uppercased()]])
                        VStack(alignment:.leading,spacing:4) {
                            HStack {
                                Text(verbatim:thread.title).font(.headline).lineLimit(1)
                                Spacer()
                                Text(verbatim:thread.time).font(.caption).foregroundStyle(.secondary)
                            }
                            HStack {
                                let draft = core.local.drafts[thread.id.draftKey]
                                if let draft, query.isEmpty {
                                    Text(verbatim:"Draft · " + draft.body).foregroundStyle(.orange).lineLimit(2)
                                } else {
                                    Text(verbatim:thread.preview).foregroundStyle(.secondary).lineLimit(2)
                                }
                                Spacer()
                                UnreadBadge(count:thread.unread)
                            }.font(.subheadline)
                        }
                    }
                }
            }
            if failed {
                Button("Reload conversations") { load(next:!rows.isEmpty && more) }
            } else if more {
                Button("Show more chats") { load(next:true) }.disabled(pending)
            } else if rows.isEmpty && loaded && !pending {
                Text(query.isEmpty ? "No conversations yet" : "No matching chats or messages").foregroundStyle(.secondary)
            }
        } header: {
            Text(verbatim:app.name + " · " + core.carrierName(app)).textCase(nil)
        }
        .task(id:query) {
            ticket = UUID()
            rows = []
            loaded = false
            more = false
            failed = false
            if !query.isEmpty { do { try await Task.sleep(for:.milliseconds(240)) } catch { return } }
            guard !Task.isCancelled else { return }
            load()
        }
        .onChange(of:core.appRevision) { _,_ in load() }
    }
}

private struct AppChat: View {
    let app: LinkedApp
    let thread: AppThread
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var phase
    @Environment(\.accessibilityReduceMotion) private var reduced
    @FocusState private var focused: Bool
    @FocusState private var searching: Bool
    @State private var query: String
    @State private var showSearch: Bool
    @State private var history = AppHistory()
    @State private var loadID = UUID()
    @State private var loading = false
    @State private var failed = false
    @State private var sending = false
    @State private var problem = ""
    @State private var readThrough = 0
    @State private var atEnd = false
    @State private var latest = 0
    @State private var visible = false
    @State private var title: String

    init(app: LinkedApp, thread: AppThread, query: String) {
        self.app = app
        self.thread = thread
        _title = State(initialValue:thread.title)
        _query = State(initialValue:query)
        _showSearch = State(initialValue:!query.isEmpty)
    }

    private var room: AppRoom { thread.id }
    private var draft: Draft { core.local.drafts[room.draftKey] ?? Draft() }
    private var readable: Int? {
        guard visible, phase == .active, atEnd, !showSearch, !loading, !failed, !history.filtered,
              let seq = history.readThrough, seq > readThrough else { return nil }
        return seq
    }

    var body: some View {
        threadView
            .background(Wallpaper(chat:true).ignoresSafeArea())
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement:.principal) {
                    VStack(spacing:2) {
                        Text(verbatim:title).font(.headline).lineLimit(1)
                        Text(verbatim:app.name).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                    }
                }
                ToolbarItem(placement:.topBarTrailing) {
                    if showSearch {
                        Button("Done") { query = ""; showSearch = false; latest += 1 }
                    } else {
                        Button { showSearch = true; searching = true } label: {
                            Label("Search this chat",systemImage:"magnifyingglass")
                        }
                    }
                }
            }
            .safeAreaInset(edge:.top,spacing:0) {
                if showSearch {
                    TextField("Search messages",text:$query).textFieldStyle(.roundedBorder)
                        .autocorrectionDisabled().focused($searching).padding(8).background(.bar)
                }
            }
            .safeAreaInset(edge:.bottom,spacing:0) { footer }
            .onAppear { visible = true }
            .onDisappear { visible = false; loadID = UUID() }
            .onChange(of:core.folderAccount) { _,_ in dismiss() }
            .onChange(of:core.appRevision) { _,_ in
                if core.linkedApps.contains(where:{ $0.id == app.id }) {
                    if visible && !showSearch { load(refresh:true) }
                } else { dismiss() }
            }
            .task(id:query) {
                loadID = UUID()
                history = AppHistory()
                if !query.isEmpty { do { try await Task.sleep(for:.milliseconds(200)) } catch { return } }
                guard !Task.isCancelled else { return }
                load()
            }
            .task(id:readable) {
                guard let seq = readable else { return }
                do { try await Task.sleep(for:.milliseconds(350)) } catch { return }
                guard readable == seq, !Task.isCancelled else { return }
                var fields = room.fields
                fields["seq"] = seq
                let account = core.folderAccount
                core.call("plugin_read",fields,showResultMessage:false,failure:{ _ in }) { _ in
                    guard account == core.folderAccount else { return }
                    readThrough = max(seq,readThrough)
                    core.refreshApps()
                }
            }
    }

    private var threadView: some View {
        GeometryReader { viewport in
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(spacing:7) {
                    if history.more {
                        Button("Show earlier messages") { load(before:history.messages.first?.id ?? 0) }.disabled(loading)
                    }
                    if failed { Button("Reload messages") { load() } }
                    if !loading && !failed && history.loaded && history.messages.isEmpty {
                        Text(showSearch ? "No matching messages" : "No messages yet").font(.callout)
                    }
                    ForEach(history.messages) { message in
                        MessageBubble(item:message.bubble)
                    }
                    Color.clear.frame(height:1).id("end")
                        .background {
                            GeometryReader { position in
                                Color.clear.preference(key:ConversationBottom.self,
                                    value:position.frame(in:.named(ConversationAnchor.viewport)).maxY)
                            }
                        }
                }.padding(12)
            }
            .coordinateSpace(name:ConversationAnchor.viewport)
            .onPreferenceChange(ConversationBottom.self) { y in
                atEnd = y.map { $0 <= viewport.size.height + 14 } ?? false
            }
            .onChange(of:viewport.size.height) { _,_ in if focused { latest += 1 } }
            .defaultScrollAnchor(.bottom)
            .scrollDismissesKeyboard(.interactively)
            .onChange(of:history.messages.last?.id) { previous,_ in
                guard previous == nil || atEnd else { return }
                proxy.scrollTo("end",anchor:.bottom)
            }
            .onChange(of:latest) { _,_ in
                withAnimation(reduced ? nil : .easeOut(duration:0.2)) { proxy.scrollTo("end",anchor:.bottom) }
            }
            .onChange(of:focused) { _,active in if active { latest += 1 } }
        }
        }
    }

    @ViewBuilder private var footer: some View {
        if showSearch {
            Button("Show conversation") { query = ""; showSearch = false; latest += 1 }
                .padding(10).background(.regularMaterial,in:Capsule()).padding(8)
        } else if history.loaded && !history.filtered {
            VStack(spacing:5) {
                if !problem.isEmpty { Text(problem).font(.callout).foregroundStyle(.primary) }
                if history.target.isEmpty {
                    Label("Replies unavailable",systemImage:"lock").font(.callout)
                        .frame(maxWidth:.infinity).padding(5)
                } else {
                    HStack(alignment:.bottom) {
                        ChatMessageField(text:Binding(get:{ draft.body },set:{ text in
                            core.edit { $0.update(Draft(body:text),in:room.draftKey) }
                        }),focused:$focused)
                        Button(action:send) {
                            Image(systemName:"arrow.up.circle.fill").font(.largeTitle)
                        }.accessibilityLabel("Send")
                            .disabled(sending || loading || failed || draft.body.trimmingCharacters(in:.whitespacesAndNewlines).isEmpty)
                    }
                }
            }.padding(8).background(.bar)
        }
    }

    private func load(before: Int = 0, refresh: Bool = false) {
        let token = UUID()
        loadID = token
        loading = true
        failed = false
        let account = core.folderAccount
        var fields = room.fields
        fields["before"] = before
        if !query.isEmpty { fields["query"] = query }
        func finish(_ response: JSON) {
            guard loadID == token, account == core.folderAccount else { return }
            loading = false
            if !history.include(response,before:before,searching:!query.isEmpty,refresh:refresh) { failed = true; return }
            if !response.text("title").isEmpty { title = response.text("title") }
        }
        core.call("plugin_history",fields,showResultMessage:false,failure:{ _ in finish([:]) },done:finish)
    }

    private func send() {
        let value = draft
        guard !sending, !loading, !failed, !showSearch, let fields = room.reply(to:history.target,draft:value) else { return }
        guard value.body.unicodeScalars.count <= 3000 else {
            problem = "Shorten your reply to 3,000 characters."
            return
        }
        let account = core.folderAccount
        problem = ""
        sending = true
        core.call("plugin_reply",fields,showResultMessage:false,failure:{ error in
            guard account == core.folderAccount else { return }
            sending = false
            problem = error.text("code") == "conflict" ? "Reply target changed. Review the latest message and tap Send again." :
                "Couldn’t send. Check the conversation before trying again."
            load(refresh:true)
        }) { result in
            guard account == core.folderAccount else { return }
            sending = false
            if result.text("status") == "queued" {
                core.edit { $0.acknowledge(value.token,in:room.draftKey) }
                latest += 1
            } else { problem = "Check the latest message before trying again." }
            load(refresh:true)
            core.refreshApps()
        }
    }
}
