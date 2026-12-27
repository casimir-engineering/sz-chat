import SwiftUI
import UIKit

/// To the library a channel is a chat like any other. Here is what only channels have: where feedback came from,
/// and what is done. Nothing in a channel reaches the Assistant.
enum ChannelChat {
    static func isRef(_ id: String) -> Bool { id.hasPrefix("channel:") }
    static func ref(_ raw: String) -> String { "channel:" + raw }
    static func raw(_ id: String) -> String { String(id.dropFirst("channel:".count)) }

    /// The longest message in a channel, in Unicode scalars.
    static let longest = 8000
    /// Leaves room for the text within the 2 MB of one message.
    private static let photo = 1_500_000
    static let unreadable = "This photo couldn’t be opened. Try another one."

    static func sent(_ item: JSON) -> Bool {
        !item.rows("actions").contains { ["retry_item","cancel_message","cancel_transfer"].contains($0.text("action")) }
    }

    /// An item that says another one is done isn’t marked itself.
    static func markable(_ item: JSON) -> Bool { !item.flag("mark") && sent(item) }

    static func takes(_ part: ForwardBatch.Part) -> Bool {
        switch part {
        case .text(let text): text.unicodeScalars.count <= longest
        case .file(let file, let caption):
            caption.unicodeScalars.count <= longest && PrivateMedia.photos.contains(file.pathExtension.lowercased())
        }
    }

    static func reason(_ code: String, in chat: String) -> String? {
        guard isRef(chat) else { return nil }
        switch code {
        case "busy": return "Many messages are still waiting to be sent. Try again in a few minutes."
        case "too_large": return "This is too large to send. Choose another photo or shorten the text."
        default: return nil
        }
    }

    /// The copies of photos on their way to a channel, as small as it takes them and without their place and camera
    /// details. Nil if one of them can’t be opened. For a linked app they are made smaller as [photos] says. Chats
    /// between friends get the files as they are.
    static func fitting(_ files: [JSON], for chat: String, photos: LinkedPhoto.Way = .smaller, done: @escaping ([JSON]?) -> Void) {
        if LinkedChat.isRef(chat), photos != .file, files.contains(where:{ PrivateMedia.photos.contains(URL(fileURLWithPath:$0.text("path")).pathExtension.lowercased()) }) {
            DispatchQueue.global(qos:.userInitiated).async {
                let made = LinkedPhoto.made(files,photos)
                DispatchQueue.main.async { done(made) }
            }
            return
        }
        guard isRef(chat), !files.isEmpty else { done(files); return }
        DispatchQueue.global(qos:.userInitiated).async {
            let made = files.map { file -> JSON? in
                let old = URL(fileURLWithPath:file.text("path"))
                let folder = PrivateMedia.root.appendingPathComponent(PrivateMedia.outgoing + "/" + UUID().uuidString,isDirectory:true)
                let target = folder.appendingPathComponent("Photo.jpg")
                guard let bytes = SmallPicture.fitting(old,limit:photo),
                      (try? FileManager.default.createDirectory(at:folder,withIntermediateDirectories:true)) != nil,
                      (try? bytes.write(to:target,options:[.atomic,.completeFileProtectionUntilFirstUserAuthentication])) != nil else { return nil }
                return ["path":target.path,"display_name":target.lastPathComponent]
            }
            tidy(files,for:chat)
            let whole = made.compactMap { $0 }
            if whole.count < files.count { tidy(whole,for:chat) }
            DispatchQueue.main.async { done(whole.count < files.count ? nil : whole) }
        }
    }

    /// Small pictures are read during the call. A channel’s photos are too: the library keeps its own.
    static func tidy(_ files: [JSON], for chat: String) {
        for file in files {
            SmallPicture.remove(file.text("preview"))
            let folder = URL(fileURLWithPath:file.text("path")).deletingLastPathComponent()
            if isRef(chat), folder.deletingLastPathComponent().lastPathComponent == PrivateMedia.outgoing {
                try? FileManager.default.removeItem(at:folder)
            }
        }
    }

    /// Up to version 31 the photo of a message that wasn’t sent yet was kept elsewhere.
    static func keepOldDraft(_ chat: String, account: String) {
        guard isRef(chat) else { return }
        let name = Data(raw(chat).utf8).map { String(format:"%02x",$0) }.joined()
        let old = PrivateMedia.root.appendingPathComponent("ChannelDrafts/" + name + ".jpg")
        guard let photo = try? PendingMedia(importing:old), PastedPicture.keep(photo,for:chat,account:account) != nil else { return }
        try? FileManager.default.removeItem(at:old)
    }
}

/// Who sent feedback and can be answered. Empty for someone who didn’t leave their contact.
struct FeedbackSender: Codable, Equatable {
    var friendsID = ""
    var name = ""
    /// The chat with them, if they’re a friend.
    var chat = ""

    init?(_ item: JSON) {
        let contact = item.object("feedback").object("contact")
        guard !item.object("feedback").isEmpty else { return nil }
        friendsID = contact.text("friends_id")
        name = contact.text("name")
        chat = contact.text("conversation_id")
    }

    /// What the button to them says.
    var answer: String? {
        friendsID.isEmpty ? nil : (chat.isEmpty ? "Add " : "Message ") + (name.nonempty ?? friendsID) + (chat.isEmpty ? " to answer" : "")
    }
}

extension Friends {
    /// The library fetches new items while the app is in front.
    func watchChannels() {
        guard ready, supportsFeedback else { return }
        call("channels_watch",["on":sceneActive],showResultMessage:false,failure:{ _ in },done:nil)
    }
}

struct ChannelIcon: View {
    var size: CGFloat = 52
    var body: some View {
        Image(systemName:"exclamationmark.bubble.fill").shown().font(.system(size:size * 0.42,weight:.semibold))
            .foregroundStyle(.white).frame(width:size,height:size).background(Color.orange.gradient,in:Circle())
            .accessibilityHidden(true)
    }
}

/// Under a message: where feedback came from, how to answer it, and that it is done.
struct ChannelLines: View {
    let item: JSON
    let answer: ((FeedbackSender) -> Void)?
    let showDone: (() -> Void)?

    private var origin: String {
        let from = item.object("feedback")
        let app = from.object("app")
        let version = app.text("version") + (app.text("build").isEmpty ? "" : " (\(app.text("build")))")
        return [from.text("screen"),version,from.text("device"),from.text("system")].filter { !$0.isEmpty }.joined(separator:" · ")
    }

    var body: some View {
        if !origin.isEmpty { Text(verbatim:origin).font(.caption).foregroundStyle(.secondary) }
        if let answer, let sender = FeedbackSender(item), let title = sender.answer {
            Button(title) { answer(sender) }.font(.subheadline).buttonStyle(.borderless)
        }
        let done = item.object("done")
        if !done.isEmpty {
            Button { showDone?() } label: {
                HStack(alignment:.firstTextBaseline,spacing:5) {
                    Text("✅").shown().accessibilityHidden(true)
                    if done.text("text").isEmpty { Words("Done") } else { Text(verbatim:done.text("text")).multilineTextAlignment(.leading) }
                    if done.flag("sending") { Words("Sending…").foregroundStyle(.secondary) }
                }.font(.footnote).contentShape(Rectangle())
            }.buttonStyle(.plain).accessibilityHint("Shows who marked it as done, and when")
        }
    }
}

/// Over the message field while feedback is being answered: who sent it doesn’t read the channel.
struct AnswerNote: View {
    let sender: FeedbackSender
    let answer: (FeedbackSender) -> Void

    var body: some View {
        VStack(alignment:.leading,spacing:4) {
            Words("The person who sent this feedback won’t see your answer.").font(.footnote).foregroundStyle(.secondary)
            if let title = sender.answer { Button(title) { answer(sender) }.font(.footnote) }
        }.frame(maxWidth:.infinity,alignment:.leading).padding(.horizontal,8)
    }
}

/// Everything, or only what isn’t done yet.
struct ChannelFilter: View {
    @Binding var onlyOpen: Bool
    var body: some View {
        Picker("Show",selection:$onlyOpen) {
            Text("All").tag(false)
            Text("Open").tag(true)
        }.pickerStyle(.segmented).padding(.horizontal,12).padding(.vertical,6).background(.bar)
    }
}

/// Marks items as done, and tells who did it.
struct MarkDialogs: ViewModifier {
    let chat: String
    @Binding var marking: JSON?
    @Binding var asked: JSON?
    @EnvironmentObject private var core: Friends
    @State private var words = ""
    /// What couldn’t be saved is still there the next time.
    @State private var unsaved = ""

    private static let longest = 200
    private static func short(_ text: String) -> String {
        var short = text
        while short.unicodeScalars.count > longest { short.removeLast() }
        return short
    }

    private static func facts(_ done: JSON) -> String {
        let author = done.object("author")
        let name = author.flag("mine") ? "You" : author.text("name").nonempty ?? author.text("friends_id").nonempty ?? "No name"
        let at = (done["timestamp_ms"] as? NSNumber)?.intValue ?? 0
        return [name,at > 0 ? ChatTime.day(at) + " " + ChatTime.clock(at) : "",done.flag("sending") ? "Not sent yet" : ""]
            .filter { !$0.isEmpty }.joined(separator:"\n")
    }

    private func mark(_ item: JSON) {
        let text = Self.short(words.split(whereSeparator:\.isNewline).joined(separator:" ").trimmingCharacters(in:.whitespaces))
        unsaved = text
        core.mark(item,done:true,text:text,in:chat) { unsaved = "" }
    }

    func body(content: Content) -> some View {
        content
            .onChange(of:marking != nil) { _,on in if on { words = unsaved } }
            .alert("Mark as done",isPresented:Binding(get:{ marking != nil },set:{ if !$0 { marking = nil } }),presenting:marking) { item in
                TextField("In Android 40",text:$words)
                Button("Mark as done") { mark(item) }
                Button("Cancel",role:.cancel) {}
            } message: { _ in Text("You can add a few words, for example which version it’s in. Everyone in this channel sees them.") }
            .onChange(of:words) { _,now in
                let short = Self.short(now)
                if short != now { words = short }
            }
            .alert("Marked as done",isPresented:Binding(get:{ asked != nil },set:{ if !$0 { asked = nil } }),presenting:asked) { _ in
                Button("OK",role:.cancel) {}
            } message: { item in Text(verbatim:Self.facts(item.object("done"))) }
    }
}

extension Friends {
    /// For everyone in the channel.
    func mark(_ item: JSON, done: Bool, text: String = "", in chat: String, saved: @escaping () -> Void = {}) {
        var fields: JSON = ["channel_id":ChannelChat.raw(chat),"item":item.text("item_id"),"done":done]
        if done && !text.isEmpty { fields["text"] = text }
        call("channel_done",fields,showResultMessage:false,failure:{ [weak self] error in
            // Somebody deleted it meanwhile.
            guard error.text("code") != "not_found" else { return }
            self?.notice = ChannelChat.reason(error.text("code"),in:chat)
                ?? (done ? "Couldn’t mark it as done. Try again." : "Couldn’t mark it as open. Try again.")
        }) { _ in saved() }
    }
}
