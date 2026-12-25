import SwiftUI

/// Messages on their way to another chat, in the order they were written.
struct ForwardBatch: Identifiable {
    enum Part { case text(String), file(URL, caption: String) }
    let id = UUID()
    let parts: [Part]
    let summary: String
    var hasFiles: Bool { parts.contains { if case .file = $0 { return true } else { return false } } }

    func fits(_ chat: ChatFeatures) -> Bool {
        parts.allSatisfy {
            guard case .file(let file, _) = $0 else { return true }
            return chat.file || chat.photo && PrivateMedia.photos.contains(file.pathExtension.lowercased())
        }
    }

    init?(_ items: [JSON]) {
        var parts = [Part]()
        var lines = [String]()
        for item in items {
            let message = MessageContent(item)
            let words = item.text("text").isEmpty ? "" : message.body
            // What a photo can say below it, everywhere.
            let short = words.utf8.count <= 4096
            if let path = message.path, PrivateMedia.directory(of:path) != nil {
                parts.append(.file(URL(fileURLWithPath:path),caption:short ? words : ""))
                lines.append(words.isEmpty ? message.title : words)
                if short || words.isEmpty { continue }
            } else if !words.isEmpty { lines.append(words) }
            if !words.isEmpty { parts.append(.text(words)) }
        }
        guard !parts.isEmpty else { return nil }
        self.parts = parts
        summary = lines.joined(separator:"\n")
    }
}

struct ForwardSheet: View {
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var phase
    let source: String
    let batch: ForwardBatch
    @State private var target: JSON?
    @State private var query = ""

    /// Each kind of chat says in its own way that one can write there now.
    private func accepts(_ row: JSON) -> Bool {
        let id = row.text("conversation_id")
        guard id != source else { return false }
        if ChannelChat.isRef(id) { return row.flag("can_send") && batch.parts.allSatisfy(ChannelChat.takes) }
        if LinkedChat.isRef(id) { return row.flag("can_send") && (!batch.hasFiles || !row.text("drop_label").isEmpty) }
        if GroupChat.rawID(id) != nil { return row.text("group_state") == "active" && batch.fits(ChatFeatures(row,id:id)) }
        return ChatState.canForward(row,from:source)
    }

    private var chats: [JSON] {
        (core.groupRows + core.chatRows + core.linkedRows).filter(accepts).sorted { ($0["timestamp_ms"] as? NSNumber)?.intValue ?? 0 > ($1["timestamp_ms"] as? NSNumber)?.intValue ?? 0 }
    }

    private func confirm(_ recipient: JSON) {
        let id = recipient.text("conversation_id")
        guard let row = chats.first(where: { $0.text("conversation_id") == id }), row.text("title") == recipient.text("title") else {
            dismiss()
            core.notice = "This chat is no longer available."
            return
        }
        dismiss()
        core.forward(batch,to:id,title:recipient.text("title"))
    }

    var body: some View {
        NavigationStack {
            List {
                Section(words:"Message") { Text(verbatim: batch.summary).lineLimit(4) }
                Section(words:"Chats") {
                    let all = chats
                    let rows = all.filter { PickMatch.matches(query,$0.text("title")) }
                    PickSearch(query:$query,count:all.count,prompt:"Search chats")
                    if all.isEmpty { Words("No chats to forward to").foregroundStyle(.secondary) } else if rows.isEmpty { NothingFound() }
                    ForEach(rows.indices, id: \.self) { index in
                        let row = rows[index]
                        Button { target = row } label: {
                            HStack {
                                Avatar(row: row)
                                Text(verbatim: row.text("title")).foregroundStyle(Color.primary)
                                Spacer()
                                RouteBadge(row.object("route"))
                            }
                        }.tint(.primary)
                    }
                }
            }
            .screen("Forward message")
            .toolbar { Button(words:"Cancel") { dismiss() } }
            .alert(batch.parts.count > 1 ? "Forward these messages?" : "Forward this message?",
                                isPresented: Binding(get: { target != nil }, set: { if !$0 { target = nil } }),
                                presenting: target) { row in
                Button("Forward to " + row.text("title")) { confirm(row) }
                Button("Cancel", role: .cancel) {}
            }
        }
        .overlay { if phase != .active { Color(uiColor: .systemBackground).ignoresSafeArea() } }
        .onChange(of: core.ready) { _, ready in if !ready { dismiss() } }
    }
}

extension Friends {
    /// One part follows the other, so they arrive in order.
    func forward(_ batch: ForwardBatch, to id: String, title: String) {
        func next(_ index: Int) {
            guard index < batch.parts.count else { notice = "Forwarded to " + title; return }
            let failed: (JSON) -> Void = { _ in
                self.notice = index == 0 ? "Couldn’t forward to \(title). Try again."
                    : "Only \(index) of \(batch.parts.count) were forwarded to \(title)."
            }
            let token = batch.id.uuidString + "-\(index)"
            switch batch.parts[index] {
            case .text(let text):
                let group = GroupChat.rawID(id)
                call(group == nil ? "send_message" : "send_group_message",
                     [group == nil ? "conversation_id" : "group_id":group ?? id,"text":text,"client_token":token],
                     showResultMessage:false,failure:failed) { _ in next(index + 1) }
            case .file(let file, let caption):
                copyOut([file]) { files in
                    guard let files else { failed([:]); return }
                    guard caption.isEmpty else {
                        ChannelChat.fitting(files,for:id) { files in
                            guard let files else { failed([:]); return }
                            self.call("send_message",["conversation_id":id,"text":caption,"client_token":token,"attachments":files],showResultMessage:false,
                                      failure:{ error in ChannelChat.tidy(files,for:id); failed(error) }) { _ in
                                ChannelChat.tidy(files,for:id)
                                next(index + 1)
                            }
                        }
                        return
                    }
                    self.sendFiles(files,to:id,token:token,failure:failed) { next(index + 1) }
                }
            }
        }
        next(0)
    }
}
