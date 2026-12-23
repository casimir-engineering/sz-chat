import SwiftUI
import AVFoundation
import PhotosUI
import UniformTypeIdentifiers

struct Actions: View {
    @EnvironmentObject var core: Friends
    let item: JSON
    let key: String

    var body: some View {
        let allowed = ["retry_item", "cancel_message", "accept_offer", "decline_offer", "cancel_transfer", "fetch_from_device", "fetch_from_friend",
                       "accept_request", "decline_request", "cancel_request", "approve_join", "deny_join"]
        let actions = item.rows("actions").filter { allowed.contains($0.text("action")) }
        HStack {
            ForEach(actions.indices, id: \.self) { i in
                let action = actions[i]
                Button(action.text("label")) {
                    switch action.text("action") {
                    case "retry_item": core.call("retry_item", ["item_id": item.text("item_id")])
                    case "cancel_message": core.call("cancel_message", ["message_id": item.text("item_id")])
                    default: core.call(action.text("action"), [key: item.text(key)])
                    }
                }
                .buttonStyle(.bordered)
            }
        }
    }
}

struct Chat: View {
    @EnvironmentObject var core: Friends
    let id: String
    var initialMessage: String? = nil
    @State private var forwarding: ForwardText?
    @State private var info: MessageInfo.Request?
    @State private var atBottom = false
    @Environment(\.scenePhase) private var phase
    private var group: String? { GroupChat.rawID(id) }
    @State private var members = false
    @State private var confirmGroupCall = false
    @State private var searching = false
    @State private var showingContact = false
    @State private var removedContact = false
    @State private var followingLatest = true
    @State private var centering = ""
    @State private var latestRequest = 0
    @GestureState private var draggingHistory = false
    @FocusState private var focused: Bool
    @Environment(\.accessibilityReduceMotion) private var reduced
    @Environment(\.dismiss) private var dismiss
    private var draft: Draft { core.local.drafts[id] ?? Draft() }

    private func revise(body: String? = nil, quote: String? = nil) {
        let value = Draft(body: body ?? draft.body, quote: quote ?? draft.quote)
        core.edit { $0.update(value, in: id) }
    }
    @State private var selecting = false
    @State private var photos = false
    @State private var picked: PhotosPickerItem?
    @State private var pending: PendingMedia?
    @State private var voice = false
    @State private var importing = false
    @State private var sending = false

    var body: some View {
        let data = core.visibleChat(id)
        let header = data.object("header")
        messageHistory(data)
        .background(Wallpaper(chat: true).ignoresSafeArea())
        .safeAreaInset(edge: .bottom) {
            if data.flag("has_later") {
                Button { followingLatest = true; core.open(id); latestRequest += 1 } label: {
                    Label("Return to latest",systemImage:"arrow.down.circle.fill").padding(8)
                }.background(.regularMaterial,in:Capsule())
            } else if !data.text("group_notice").isEmpty {
                Label(data.text("group_notice"), systemImage:"info.circle")
                    .font(.callout).multilineTextAlignment(.leading).padding().frame(maxWidth:.infinity).background(.bar)
            } else if data.object("composer").flag("visible") { composer }
        }
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItemGroup(placement: .topBarTrailing) {
                if group == nil && core.supportsCalls &&
                    core.list.rows("rows").contains(where: { $0.text("conversation_id") == id && ChatState.canForward($0, from:"") }) {
                    Button { DirectCalls.shared.start(id) } label: { Label("Direct voice call", systemImage:"phone") }
                }
                if group != nil {
                    if core.supportsGroupCalls && GroupChat.canHost(core.chat,id:id) {
                        Button { confirmGroupCall = true } label: { Label("Call group",systemImage:"phone") }
                    }
                    Button { members = true } label: { Label("Group members", systemImage:"person.3") }
                }
                if group == nil || (core.supportsGroupSearch && data.text("group_state") == "active") {
                    Button { searching = true } label: { Label("Search this chat", systemImage: "magnifyingglass") }
                }
            }
            ToolbarItem(placement: .principal) {
                if group == nil && id != "you" && !header.text("title").isEmpty {
                    Button { showingContact = true } label: {
                        chatTitle(header)
                    }
                    .buttonStyle(.plain)
                    .accessibilityHint("Opens contact info")
                } else {
                    chatTitle(header)
                }
            }
        }
        .alert("Call group?",isPresented:$confirmGroupCall) {
            Button("Call group") { DirectCalls.shared.startGroup(id) }
            Button("Cancel",role:.cancel) {}
        } message: {
            if core.supportsGroupMedia {
                Text("Your device mixes voices. Anyone can share video. Members may connect directly to keep talking after you leave.")
            } else {
                Text("Your device mixes voices. Only you can share video. The call ends when you leave.")
            }
        }
        .fileImporter(isPresented: $selecting, allowedContentTypes: [.item], allowsMultipleSelection: true) { result in
            switch result {
            case .success(let urls): core.attach(urls, to: id)
            case .failure: core.notice = "Could not import the selected file."
            }
        }
        .photosPicker(isPresented:$photos, selection:$picked, matching:.any(of:[.images,.videos]), preferredItemEncoding:.current)
        .task(id:picked) {
            guard let selected = picked else { return }
            importing = true
            defer { importing = false; picked = nil }
            let media = try? await selected.loadTransferable(type:ImportedMedia.self)
            guard !Task.isCancelled, core.chat.text("conversation_id") == id else { return }
            if let media { pending = media.pending }
            else { core.notice = "This photo or video couldn’t be imported. Choose a supported format or attach it as a file." }
        }
        .sheet(item:$pending) { item in
            PrivatePreview(path:item.url.path, pending:item, conversation:id)
        }
        .sheet(item: $info) { MessageInfoSheet(request: $0) }
        .sheet(isPresented:$voice) { VoiceNote(conversation:id) }
        .sheet(isPresented:$members) { GroupMembers() }
        .sheet(item: $forwarding) { ForwardSheet(source: id, message: $0) }
        .sheet(isPresented: $searching) { ConversationSearch(id: id) }
        .sheet(isPresented: $showingContact, onDismiss: {
            if removedContact { dismiss() }
        }) {
            ConversationDetails(id: id) { removedContact = true }
        }
        .task(id: visibleUnread(data)) {
            guard let through = visibleUnread(data), let group else { return }
            // Let a jump or sheet transition settle before marking the page seen.
            do { try await Task.sleep(for: .milliseconds(350)) } catch { return }
            guard !Task.isCancelled, visibleUnread(core.chat) == through else { return }
            core.call("mark_group_read", ["group_id": group, "through_history_id": through],
                      showResultMessage: false, failure: { _ in }, done: nil)
        }
        .onAppear { core.open(id, at: initialMessage) }
        .onDisappear { core.close() }
    }

    private func visibleUnread(_ data: JSON) -> String? {
        guard phase == .active, atBottom, !draggingHistory, core.ready, core.supportsMesh,
              !searching, !members, info == nil, forwarding == nil, !confirmGroupCall else { return nil }
        return GroupChat.readThrough(data, id: id)
    }

    private func messageHistory(_ data: JSON) -> some View {
        let header = data.object("header")
        let items = data.rows("items")
        let request = data.object("request")
        let highlight = data.text("highlight_item_id")
        return GeometryReader { viewport in
            ScrollViewReader { proxy in
                ScrollView {
                    LazyVStack(spacing: 7) {
                        if data.flag("has_earlier") {
                            Button("Show earlier messages") { followingLatest = false; core.earlier() }
                        }
                        if data.text("group_state") == "invited" && data.text("group_notice").isEmpty {
                            GroupInvitation(id:id, members:$members)
                        } else if group != nil && data.text("group_notice").isEmpty && !data.text("group_state").isEmpty && !data.object("composer").flag("enabled") {
                            Text(header.text("subtitle")).font(.callout).padding(12).background(.regularMaterial, in:Capsule())
                        }
                        if !request.isEmpty {
                            VStack(spacing: 8) {
                                Text(request.text("title")).font(.headline)
                                Text(request.text("subtitle"))
                                Text(request.text("code_prompt"))
                                Text(request.text("comparison_code")).font(.title.monospacedDigit())
                                Actions(item: request.merging(["conversation_id":id]) { _, new in new }, key: "conversation_id")
                            }
                            .multilineTextAlignment(.center).padding().background(.regularMaterial, in: RoundedRectangle(cornerRadius: 16))
                        }
                        ForEach(items.indices, id: \.self) { index in
                            let item = items[index]
                            MessageBubble(item: item)
                                .background(item.flag("highlighted") ? Color.accentColor.opacity(0.18) : Color.clear,
                                            in: RoundedRectangle(cornerRadius: 14))
                                .contextMenu {
                                    if core.supportsMesh, let request = MessageInfo.Request(conversation: id, item: item) {
                                        Button { info = request } label: { Label("Info", systemImage: "info.circle") }
                                    }
                                    if item.text("kind") == "message", !item.text("text").isEmpty {
                                        if core.chat.object("composer").flag("enabled") {
                                            Button {
                                                revise(quote: Draft.excerpt(item.text("text")))
                                                focused = true
                                            } label: { Label("Reply", systemImage: "arrowshape.turn.up.left") }
                                        }
                                        Button { forwarding = ForwardText(text: item.text("text")) }
                                            label: { Label("Forward", systemImage: "arrowshape.turn.up.right") }
                                    }
                                }
                                .task(id: centering == item.text("item_id")) {
                                    // LazyVStack estimates heights for unrendered cells. Once the
                                    // requested bubble exists, resolve its actual center exactly once.
                                    guard !centering.isEmpty, centering == item.text("item_id") else { return }
                                    await Task.yield()
                                    guard !Task.isCancelled, centering == highlight, !draggingHistory else { return }
                                    centering = ""
                                    proxy.scrollTo(highlight, anchor: .center)
                                }
                                .transition(reduced ? .identity : .move(edge: .bottom).combined(with: .opacity))
                                .id(item.text("item_id"))
                        }
                        Color.clear.frame(height: 1)
                            .background {
                                GeometryReader { position in
                                    Color.clear.preference(key: ConversationBottom.self,
                                                           value: position.frame(in: .named(ConversationAnchor.viewport)).maxY)
                                }
                            }
                            .id(ConversationAnchor.latest)
                            .accessibilityHidden(true)
                    }
                    .animation(reduced || !highlight.isEmpty ? nil : .spring(response: 0.3, dampingFraction: 0.9),
                               value: items.last?.text("item_id"))
                    .padding(12)
                }
                .coordinateSpace(name: ConversationAnchor.viewport)
                .defaultScrollAnchor(.bottom)
                .scrollDismissesKeyboard(.interactively)
                .simultaneousGesture(DragGesture().updating($draggingHistory) { drag, dragging, _ in
                    dragging = abs(drag.translation.height) > abs(drag.translation.width)
                })
                .onPreferenceChange(ConversationBottom.self) { bottom in
                    let nearLatest = bottom.map { $0 <= viewport.size.height + 40 } ?? false
                    atBottom = bottom.map { $0 <= viewport.size.height + 14 } ?? false
                    if nearLatest || draggingHistory { followingLatest = nearLatest }
                }
                .onChange(of: items.last?.text("item_id")) { _, _ in
                    if followingLatest && highlight.isEmpty { proxy.scrollTo(ConversationAnchor.latest, anchor: .bottom) }
                }
                .onChange(of: highlight, initial: true) { _, hit in
                    centering = hit
                    if !hit.isEmpty {
                        followingLatest = false
                        proxy.scrollTo(hit, anchor: .center)
                    }
                }
                .onChange(of: viewport.size.height) { _, _ in
                    guard followingLatest else { return }
                    // Scroll after SwiftUI applies the new inset. Doing this during
                    // layout jumps to the final position ahead of the keyboard.
                    DispatchQueue.main.async {
                        guard followingLatest, !draggingHistory else { return }
                        withAnimation(reduced ? nil : .timingCurve(0.22, 0.42, 0.27, 1, duration: 0.29)) {
                            proxy.scrollTo(ConversationAnchor.latest, anchor: .bottom)
                        }
                    }
                }
                .onChange(of: focused) { _, isFocused in
                    if isFocused && !followingLatest {
                        followingLatest = true
                        proxy.scrollTo(ConversationAnchor.latest, anchor: .bottom)
                    }
                }
                .onChange(of: latestRequest) { _, _ in
                    followingLatest = true
                    proxy.scrollTo(ConversationAnchor.latest, anchor: .bottom)
                }
            }
        }
    }

    private func chatTitle(_ header: JSON) -> some View {
        VStack(spacing: 2) {
            Text(verbatim: header.text("title")).font(.headline).lineLimit(1)
            HStack(spacing: 5) {
                Text(verbatim: header.text("subtitle")).lineLimit(1).font(.caption).foregroundStyle(.secondary)
                RouteBadge(header.object("route"))
            }
        }
        .contentShape(Rectangle())
    }

    var composer: some View {
        VStack(spacing: 4) {
            if !draft.quote.isEmpty {
                HStack {
                    QuotedText(text: draft.quote)
                    Spacer()
                    Button { revise(quote: "") } label: { Image(systemName: "xmark.circle.fill") }
                        .accessibilityLabel("Cancel reply")
                }
                .padding(.horizontal, 8)
                .transition(.opacity.combined(with: .move(edge: .bottom)))
            }
            entry
        }
        .padding(8).background(.bar)
        .animation(reduced ? nil : .spring(response: 0.3, dampingFraction: 0.9), value: draft.quote.isEmpty)
    }

    private var entry: some View {
        HStack(alignment: .bottom) {
            if group == nil {
                if importing { ProgressView().padding(6) }
                else {
                    Menu {
                        Button { photos = true } label: { Label("Photo or video", systemImage:"photo.on.rectangle") }
                        Button { selecting = true } label: { Label("Files", systemImage:"doc") }
                    } label: { Image(systemName:"paperclip").font(.title2).padding(6) }
                    .accessibilityLabel("Attach media or files")
                }
            }
            ChatMessageField(text: Binding(get: { draft.body }, set: { revise(body: $0) }), focused: $focused)
            if group == nil && draft.body.isEmpty && draft.quote.isEmpty {
                Button { focused = false; voice = true } label: { Image(systemName:"mic.fill").font(.title2).padding(6) }
                    .accessibilityLabel("Record voice message")
            } else { sendButton }
        }
        .disabled(!core.chat.object("composer").flag("enabled"))
        .onChange(of: core.notice) { _, value in if value != nil { sending = false } }
        .onChange(of: core.ready) { _, value in if !value { sending = false } }
    }

    private var sendButton: some View {
        Button {
            guard core.ready, core.chat.text("conversation_id") == id else { return }
            let value = draft
            guard value.outgoing.utf8.count <= (core.chat.object("composer")["max_text_bytes"] as? Int ?? 32768) else {
                core.notice = "This message is too long. Shorten the message or remove the quote."
                return
            }
            sending = true
            latestRequest += 1
            let fields: JSON = [group == nil ? "conversation_id" : "group_id":group ?? id,
                                "text":value.outgoing, "client_token":value.token]
            core.call(group == nil ? "send_message" : "send_group_message", fields, failure: { reply in
                sending = false
                let message = reply.text("message")
                core.notice = GroupChat.reason(reply.text("code"))
                    ?? (message.isEmpty ? "Couldn’t send the message. Try again." : message)
            }) { _ in
                core.edit { $0.acknowledge(value.token, in: id) }
                sending = false
                if followingLatest { latestRequest += 1 }
            }
        } label: { Image(systemName: "arrow.up.circle.fill").font(.largeTitle) }
        .disabled(sending || draft.body.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
        .accessibilityLabel("Send")
    }
}

struct ChatMessageField: View {
    @Binding var text: String
    let focused: FocusState<Bool>.Binding

    var body: some View {
        TextField("Message", text:$text, axis:.vertical)
            .focused(focused)
            .autocorrectionDisabled().lineLimit(1...5).padding(.horizontal,14).padding(.vertical,9)
            .background(.background, in:RoundedRectangle(cornerRadius:20))
    }
}

private enum ConversationAnchor: Hashable { case viewport, latest }

private struct ConversationBottom: PreferenceKey {
    static let defaultValue: CGFloat? = nil
    static func reduce(value: inout CGFloat?, nextValue: () -> CGFloat?) { value = nextValue() ?? value }
}

private struct QuotedText: View {
    let text: String
    var body: some View {
        Text(verbatim: text)
            .font(.subheadline).foregroundStyle(.primary).lineLimit(3)
            .padding(.leading, 9).padding(.vertical, 3)
            .overlay(alignment: .leading) { Capsule().fill(.tint).frame(width: 3) }
    }
}

struct MessageBubble: View {
    @Environment(\.colorScheme) private var scheme
    let item: JSON
    @State private var preview = false
    private var outgoing: Bool { item.text("direction") == "out" }

    private static let cached: [UIImage] = [false, true].flatMap { dark in
        [false, true].map { outgoing in draw(dark: dark, outgoing: outgoing) }
    }

    private var bubble: UIImage { Self.cached[(scheme == .dark ? 2 : 0) + (outgoing ? 1 : 0)] }

    private static func draw(dark: Bool, outgoing: Bool) -> UIImage {
        let fill = outgoing ? UIColor(rgb: dark ? 0x23547e : 0xd9fdd3) : UIColor(rgb: dark ? 0x263141 : 0xffffff)
        return messageBubbleImage(maxCornerRadius: 16, minCornerRadius: 6, incoming: !outgoing,
                                  fillColor: fill, strokeColor: .clear, neighbors: .none, shadow: nil,
                                  wallpaper: .none, knockout: false)
    }

    var body: some View {
        if item.text("kind") == "day" {
            Text(item.text("label")).font(.caption.bold()).padding(7).background(.regularMaterial, in: Capsule())
        } else {
            HStack {
                if outgoing { Spacer(minLength: 38) }
                VStack(alignment: .leading, spacing: 4) {
                    if !item.text("group_sender").isEmpty {
                        Text(verbatim:item.text("group_sender")).font(.subheadline.bold()).foregroundStyle(.tint)
                    }
                    if item.text("kind") == "transfer" {
                        let file = item.object("file")
                        Label(file.text("name"), systemImage: "doc.fill").font(.headline)
                        Text(item.text("meta_label")).font(.caption)
                        Text(item.text("status_label")).font(.caption)
                        if let path = item.rows("actions").first(where: { ["open_file", "open"].contains($0.text("action")) })?["path"] as? String {
                            Button("Preview") { preview = true }
                                .sheet(isPresented: $preview) { PrivatePreview(path: path) }
                        }
                        Actions(item: item, key: "transfer_id")
                    } else {
                        let parsed = Draft.parse(item.text("text"))
                        if !parsed.quote.isEmpty { QuotedText(text: parsed.quote) }
                        Text(verbatim: parsed.body.isEmpty ? item.text("label") : parsed.body)
                        if !item.rows("actions").isEmpty { Actions(item: item, key: "item_id") }
                    }
                    Text([item.text("time_label"), item.object("status").text("label")].filter { !$0.isEmpty }.joined(separator: " · "))
                        .font(.caption2).foregroundStyle(.secondary)
                }
                .padding(.horizontal, 17).padding(.vertical, 9)
                .background {
                    let image = bubble
                    let inset = image.capInsets
                    Image(uiImage: image).resizable(capInsets: EdgeInsets(top: inset.top, leading: inset.left,
                                                                          bottom: inset.bottom, trailing: inset.right))
                }
                if !outgoing { Spacer(minLength: 38) }
            }
        }
    }
}
