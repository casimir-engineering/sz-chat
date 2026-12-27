import SwiftUI

/// Sends messages again that didn’t go out, one after the other, and none twice.
final class SendAgain: ObservableObject {
    static let shared = SendAgain()
    /// Tapped, and still shown as not sent.
    @Published private(set) var going = Set<String>()

    static func can(_ item: JSON) -> Bool { MessageEnd.failed(item) && item.rows("actions").contains { $0.text("action") == "retry_item" } }

    func send(_ items: [JSON]) {
        let ids = items.filter(Self.can).map { $0.text("item_id") }.filter { !going.contains($0) }
        guard !ids.isEmpty else { return }
        going.formUnion(ids)
        next(ids[...],nil)
    }

    /// The library is gone, and with it what it was asked.
    func reset() { going = []; turn += 1 }
    private var turn = 0

    private func next(_ ids: ArraySlice<String>, _ problem: String?) {
        guard let id = ids.first else {
            if let problem { Friends.shared.notice = problem }
            return
        }
        let chat = Friends.shared.chat, there = chat.rows("items")
        let file = ids.count > 1 && there.contains { $0.text("item_id") == id && $0.text("kind") == "transfer" }
        let before = Set(there.map { $0.text("item_id") }).subtracting([id])
        Friends.shared.call("retry_item",["item_id":id],showResultMessage:false,failure:{ error in
            self.going.remove(id)
            let said = error.text("message").nonempty ?? "Couldn’t send. Try again."
            // The file of this one is gone. The others can still go.
            if error.text("code") == "file_missing" { self.next(ids.dropFirst(),problem ?? said); return }
            self.going.subtract(ids)
            Friends.shared.notice = problem ?? said
        }) { _ in
            // The list shows it as on its way in a moment.
            DispatchQueue.main.asyncAfter(deadline:.now() + 1.5) { self.going.remove(id) }
            guard file else { self.next(ids.dropFirst(),problem); return }
            self.after(chat.text("conversation_id"),before,Date()) { self.next(ids.dropFirst(),problem) }
        }
    }

    /// A photo takes longer than the words written after it, which would arrive before it. In the chat of a linked app
    /// it goes as a new message, so it is the one that wasn’t there before.
    private func after(_ chat: String, _ before: Set<String>, _ start: Date, _ then: @escaping () -> Void) {
        let past = Date().timeIntervalSince(start), now = Friends.shared.chat
        let way = now.rows("items").first { $0.text("kind") == "transfer" && MessageEnd.sign($0) == .waiting && !before.contains($0.text("item_id")) }
        // It takes a moment to show. Not under way later: the other side can’t be reached now, and all wait there.
        let long = way.map { ["queued","connecting"].contains(MessageEnd.outcome($0)) ? 6.0 : 120 } ?? 1.2
        guard now.text("conversation_id") == chat, past < long else { return then() }
        DispatchQueue.main.asyncAfter(deadline:.now() + 0.3) { [turn] in
            guard turn == self.turn else { return }
            self.after(chat,before,start,then)
        }
    }
}

/// What tries once more, wherever something didn’t work.
struct AgainLabel: View {
    var body: some View {
        HStack(spacing:4) {
            Image(systemName:"arrow.clockwise.circle.fill").shown()
            Words("Try again")
        }.foregroundStyle(.tint).accessibilityElement(children:.combine)
    }
}

/// Below the last of the messages that weren’t sent.
struct UnsentLine: View {
    let items: [JSON]
    @ObservedObject private var again = SendAgain.shared

    var body: some View {
        let able = items.filter(SendAgain.can)
        ViewThatFits(in:.horizontal) {
            HStack(spacing:10) { words; button(able) }
            VStack(alignment:.trailing,spacing:0) { words.padding(.top,6); button(able) }.padding(.bottom,able.isEmpty ? 0 : 4)
        }
        .font(.footnote)
        .padding(.horizontal,11)
        .background(.regularMaterial,in:RoundedRectangle(cornerRadius:14))
        .padding(.leading,38).padding(.trailing,8)
        .frame(maxWidth:.infinity,alignment:.trailing)
        .keepsTaps()
    }

    private var words: some View {
        Group {
            if items.count > 1 { Text("\(items.count) messages not sent").shown() }
            else {
                let why = items.first.map(MessageEnd.why) ?? ""
                Text(verbatim:why).shown(ifFixed:why)
            }
        }.foregroundStyle(.red).multilineTextAlignment(.trailing).fixedSize(horizontal:false,vertical:true).padding(.vertical,5)
    }

    @ViewBuilder private func button(_ able: [JSON]) -> some View {
        if !able.isEmpty {
            Button { again.send(able) } label: { AgainLabel().fontWeight(.semibold).frame(minHeight:44).contentShape(Rectangle()) }
                .buttonStyle(.plain).disabled(able.allSatisfy { again.going.contains($0.text("item_id")) })
                // Its room to touch reaches over the edge.
                .padding(.vertical,-6)
        }
    }
}

/// Beside a message that didn’t arrive. A tap shows what can be done with this one.
struct FailedSign: View {
    let item: JSON
    let delete: (() -> Void)?

    var body: some View {
        let again = SendAgain.can(item)
        let sign = Image(systemName:"exclamationmark.circle.fill").shown().font(.title3).foregroundStyle(.white,.red)
        if again || delete != nil {
            let why = MessageEnd.why(item)
            Menu {
                // Several in a row have one line together, which doesn’t say it.
                if why != "Not sent" { Section(why) { choices(again) } } else { choices(again) }
            } label: { sign.padding(11).contentShape(Rectangle()) }
                .buttonStyle(.plain).padding(-11).keepsTaps().accessibilityLabel("Not sent")
        } else { sign.accessibilityHidden(true) }
    }

    @ViewBuilder private func choices(_ again: Bool) -> some View {
        if again { Button { SendAgain.shared.send([item]) } label: { Label("Try again",systemImage:"arrow.clockwise").shown() } }
        if let delete { Button(role:.destructive,action:delete) { Label("Delete",systemImage:"trash").shown() } }
    }
}

/// A call of a linked app that comes as words only: "Voice call", its kind, and how long it took.
enum SpokenCall {
    private static let form = try! NSRegularExpression(pattern:#"^(语音通话|视频通话)Duration: (?:(\d{1,2}):)?(\d{1,2}):(\d{2})$"#)

    /// It, as the calls of SZ Chat are shown. Nil for any other message.
    static func shown(_ item: JSON) -> JSON? {
        let text = item.text("text").trimmingCharacters(in:.whitespacesAndNewlines)
        guard item.text("kind") == "message", item.object("quote").isEmpty, text.utf16.count < 48,
              let found = form.firstMatch(in:text,range:NSRange(text.startIndex...,in:text)) else { return nil }
        func part(_ at: Int) -> String { Range(found.range(at:at),in:text).map { String(text[$0]) } ?? "" }
        let video = part(1) == "视频通话"
        let hours = Int(part(2)) ?? 0, minutes = Int(part(3)) ?? 0
        // As the library writes it for its own calls.
        let length = hours > 0 ? "\(hours) h" + (minutes > 0 ? " \(minutes) min" : "") : minutes > 0 ? "\(minutes) min" : "\(Int(part(4)) ?? 0) s"
        return ["kind":"event","event":"call","text":(video ? "Video call, " : "Voice call, ") + length,"timestamp_ms":item["sent_ms"] ?? 0,"time_label":MessageEnd.time(item),
                "call":["outgoing":item.text("direction") == "out","missed":false,"video":video]]
    }
}
