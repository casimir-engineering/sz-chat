import SwiftUI

private enum Kept: String, CaseIterable, Identifiable {
    case media, voice, files
    var id: String { rawValue }
    var label: String { self == .media ? "Photos and videos" : self == .voice ? "Voice messages" : "Files" }
    func bytes(_ chat: JSON) -> Int64 { (chat["\(rawValue)_bytes"] as? NSNumber)?.int64Value ?? 0 }
    static func all(_ chat: JSON) -> Int64 { allCases.reduce(0) { $0 + $1.bytes(chat) } }
}

private func size(_ bytes: Int64) -> String { ByteCountFormatter.string(fromByteCount:bytes,countStyle:.file) }

/// The photos and files of one chat between friends, or of one’s own, before its history goes. Afterwards nobody could
/// reach them any more: on this device they are nowhere but in the chat.
enum ChatFiles {
    static func delete(_ chat: String, then: @escaping (Bool) -> Void) {
        let core = Friends.shared
        guard core.offered.contains("storage.chats"), !LinkedChat.outside(chat) else { then(true); return }
        core.call("clear_storage",["kinds":Kept.allCases.map(\.rawValue),"conversation_id":chat],showResultMessage:false,
                  failure:{ then($0.text("code") == "not_found") }) { _ in then(true) }
    }
}

/// What the chats take on this device, asked for when the page opens and after something was deleted.
@MainActor final class StorageUse: ObservableObject {
    @Published private(set) var data: JSON = [:]
    @Published private(set) var busy = false
    @Published private(set) var result: String?
    /// Those with something that can be deleted.
    var chats: [JSON] { data.rows("chats").filter { Kept.all($0) > 0 } }
    var files: Int64 { data.rows("chats").reduce(0) { $0 + Kept.all($1) + (($1["kept_bytes"] as? NSNumber)?.int64Value ?? 0) } }
    func bytes(_ key: String) -> Int64 { (data[key] as? NSNumber)?.int64Value ?? 0 }

    func load() {
        Friends.shared.call("storage",[:],showResultMessage:false,failure:{ _ in }) { [weak self] in self?.data = $0 }
    }

    fileprivate func delete(_ chat: String, _ kinds: [Kept]) {
        guard !busy else { return }
        busy = true
        result = nil
        var fields: JSON = ["kinds":kinds.map(\.rawValue)]
        if !chat.isEmpty { fields["conversation_id"] = chat }
        Friends.shared.call("clear_storage",fields,showResultMessage:false,failure:{ [weak self] _ in
            self?.done("The files couldn’t be deleted. Please try again.")
        }) { [weak self] answer in
            let kept = answer["kept"] as? Int ?? 0
            self?.done(size((answer["freed_bytes"] as? NSNumber)?.int64Value ?? 0) + " deleted." + (kept == 0 ? "" : kept == 1
                ? " One file stayed, because it is still being sent or is nowhere else."
                : " \(kept) files stayed, because they are still being sent or are nowhere else."))
        }
    }

    /// All but those of linked apps, as their chats stay.
    func deleteOwn(then: @escaping (Bool) -> Void) {
        func next(_ left: ArraySlice<String>) {
            guard let chat = left.first else { then(true); return }
            ChatFiles.delete(chat) { $0 ? next(left.dropFirst()) : then(false) }
        }
        Friends.shared.call("storage",[:],showResultMessage:false,failure:{ _ in then(false) }) {
            next($0.rows("chats").map { $0.text("conversation_id") }.filter { !$0.isEmpty }[...])
        }
    }

    /// No answers come any more.
    func lost() { busy = false }

    private func done(_ words: String) {
        busy = false
        result = words
        load()
    }
}

/// The chat whose files are about to be deleted. An empty one stands for all of them.
private struct StorageChat: Identifiable {
    let data: JSON
    var id: String { data.text("conversation_id") }
}

struct DataAndStorage: View {
    @EnvironmentObject private var core: Friends
    @StateObject private var use = StorageUse()
    @State private var asking: StorageChat?
    @State private var all = false
    @State private var erasing = false
    @State private var busy = false

    var body: some View {
        let chats = use.chats
        let history = core.settings.object("history").object("confirm")
        Form {
            if let label = core.settings.object("auto_files").text("label").nonempty {
                Section { NavigationLink { ArrivingFiles() } label: { Text(verbatim:label).shown() } }
            }
            if !use.data.isEmpty {
                Section {
                    LabeledContent { Text(verbatim:size(use.files)).shown() } label: { Words("Photos and files") }.findable("On this \(UIDevice.current.model)")
                    LabeledContent { Text(verbatim:size(use.bytes("messages_bytes"))).shown() } label: { Words("Messages") }.findable("On this \(UIDevice.current.model)",first:false)
                    LabeledContent { Text(verbatim:size(use.bytes("other_bytes"))).shown() } label: { Words("Other") }.findable("On this \(UIDevice.current.model)",first:false)
                    if chats.count > 1 { Button(words:"Delete photos and files…",role:.destructive) { asking = StorageChat(data:[:]) }.disabled(use.busy).findable("Delete photos and files…") }
                } header: { Text("On this \(UIDevice.current.model)").shown() } footer: {
                    if use.busy { ProgressView() } else if let result = use.result { Text(verbatim:result).shown() }
                }
                if !chats.isEmpty {
                    Section(words:"Photos and files by chat") {
                        ForEach((all ? chats : Array(chats.prefix(5))).map(StorageChat.init)) { one in
                            row(one).findable("Photos and files by chat",first:one.id == chats.first?.text("conversation_id"))
                        }
                        if chats.count > 5 && !all { Button { all = true } label: { Text("Show all \(chats.count) chats").shown() } }
                    }
                }
            }
            if !history.isEmpty {
                Section { Button(words:"Delete history",role:.destructive) { erasing = true }.disabled(busy || !core.ready).findable("Delete history") }
            }
        }
        .leadsToRow()
        .screen("Data and storage").navigationBarTitleDisplayMode(.inline)
        .task(id:core.ready) { if core.ready && core.offered.contains("storage.chats") { use.load() } }
        .onChange(of:core.ready) { _,ready in
            guard !ready else { return }
            use.lost()
            guard busy else { return }
            busy = false
            if core.notice == nil { core.notice = "Couldn’t finish deleting. Check your chats and try again." }
        }
        .coveredSheet(item:$asking) { chat in
            DeleteFiles(chat:chat.data,from:chat.id.isEmpty ? chats : [chat.data]) { use.delete(chat.id,$0) }
        }
        .alert(history.text("title"),isPresented:$erasing) {
            Button(history.text("confirm_label").nonempty ?? "Delete",role:.destructive,action:erase)
            Button("Cancel",role:.cancel) {}
        } message: {
            // The library’s sentence is meant for a computer, where one finds the files in a folder.
            Text(verbatim:history.text("body").replacingOccurrences(of:"Files you received stay where they were saved.",
                                                                    with:"The photos and files you received from friends are deleted from this \(UIDevice.current.model) too."))
        }
    }

    private func row(_ chat: StorageChat) -> some View {
        Button { asking = chat } label: {
            HStack(spacing:12) {
                Avatar(row:chat.data,size:40)
                VStack(alignment:.leading,spacing:2) {
                    Text(verbatim:chat.data.text("title")).foregroundStyle(Color.primary).lineLimit(1)
                    Text(verbatim:Kept.allCases.filter { $0.bytes(chat.data) > 0 }.map(\.label).joined(separator:" · ")).shown()
                        .font(.footnote).foregroundStyle(Color.secondary).lineLimit(1)
                }
                Spacer(minLength:8)
                Text(verbatim:size(Kept.all(chat.data))).shown().foregroundStyle(Color.secondary)
            }
        }.disabled(use.busy).accessibilityHint("Delete photos and files")
    }

    private func erase() {
        busy = true
        guard core.offered.contains("storage.chats") else { eraseMessages(); return }
        use.deleteOwn { gone in
            guard !gone else { eraseMessages(); return }
            busy = false
            core.notice = "Couldn’t delete the history. Try again."
            use.load()
        }
    }

    private func eraseMessages() {
        core.call("delete_history",[:],failure:{ error in
            busy = false
            core.notice = error.text("message").nonempty ?? "Couldn’t delete the history. Try again."
        }) { _ in
            busy = false
            // What was begun in those chats goes as well.
            for id in Set(core.local.drafts.keys).union((core.local.edits ?? [:]).keys) where !LinkedChat.outside(id) {
                core.edit { $0.drafts.removeValue(forKey:id); $0.edits?.removeValue(forKey:id) }
                PastedPicture.forget(id,account:core.folderAccount)
                VoiceTake.forget(id,account:core.folderAccount)
            }
            use.load()
        }
    }
}

private struct DeleteFiles: View {
    let chat: JSON
    let from: [JSON]
    let delete: ([Kept]) -> Void
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var phase
    @State private var without = Set<Kept>()

    private var note: String {
        let id = chat.text("conversation_id"), device = UIDevice.current.model
        let start = "They are deleted from this \(device). Messages stay. "
        if id.isEmpty { return start + "Some may be gone for good: you can only get one again while the person who sent it still has it." }
        if GroupChat.rawID(id) != nil {
            return start + "Some may be gone for good: you can only get one again while the person who sent it, or the one who created the group, still has it."
        }
        if LinkedChat.isRef(id) { return start + "You can download them again as long as the other app still has them." }
        return start + "Some may be gone for good: you can only get one again while \(chat.text("title")) still has it."
    }

    var body: some View {
        let sizes = Kept.allCases.map { kind in (kind,from.reduce(0) { $0 + kind.bytes($1) }) }.filter { $0.1 > 0 }
        let chosen = sizes.filter { !without.contains($0.0) }
        NavigationStack {
            Form {
                Section {
                    ForEach(sizes,id:\.0) { kind,bytes in
                        Button { if !without.insert(kind).inserted { without.remove(kind) } } label: {
                            HStack(spacing:12) {
                                Image(systemName:without.contains(kind) ? "circle" : "checkmark.circle.fill").shown()
                                    .font(.title2).foregroundStyle(without.contains(kind) ? Color.secondary : .accentColor)
                                Text(verbatim:kind.label).shown().foregroundStyle(Color.primary)
                                Spacer()
                                Text(verbatim:size(bytes)).shown().foregroundStyle(Color.secondary)
                            }
                        }.accessibilityAddTraits(without.contains(kind) ? [] : .isSelected)
                    }
                } header: {
                    Text(verbatim:chat.isEmpty ? "Delete the photos and files of all chats?" : "Delete the photos and files of \(chat.text("title"))?")
                        .font(.headline).foregroundStyle(Color.primary).textCase(nil).padding(.bottom,6)
                } footer: { Text(verbatim:note) }
                Section {
                    Button(role:.destructive) { dismiss(); delete(chosen.map(\.0)) } label: {
                        Text(verbatim:chosen.isEmpty ? "Delete" : "Delete " + size(chosen.reduce(0) { $0 + $1.1 })).shown().frame(maxWidth:.infinity)
                    }.disabled(chosen.isEmpty)
                }
            }
            .screen("Delete files",title:"").navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement:.cancellationAction) { Button(words:"Cancel") { dismiss() } } }
        }
        .presentationDetents([.medium,.large])
        .overlay { if phase != .active { Color(uiColor:.systemBackground).ignoresSafeArea() } }
    }
}
