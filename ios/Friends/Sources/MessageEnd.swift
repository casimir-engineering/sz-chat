import SwiftUI

/// When a message was sent, and whether it arrived. What a sign can't say, such as whom it waits for, stays in words.
struct MessageEnd {
    /// The same signs mean the same in every chat: a clock while a message is only on this device, one tick as soon as it has
    /// left it, also when it waits somewhere for a friend who is offline, and two once it was read.
    enum Sign { case waiting, sent, read }

    let sign: Sign?
    private let words: [(text: String, fixed: String)]
    private let meaning: String

    static func outcome(_ item: JSON) -> String {
        item.object("status").text("state").nonempty ?? (item.text("kind") == "transfer" ? item.text("state") : "")
    }

    /// Whether an own message didn't arrive and nothing more is tried.
    static func failed(_ item: JSON) -> Bool { item.text("direction") == "out" && outcome(item) == "failed" && !left(item) }

    /// Why, or only that it wasn’t sent.
    static func why(_ item: JSON) -> String {
        let said = item.object("status").text("label").nonempty ?? item.text("status_label")
        if ["","Not delivered","Failed"].contains(said) { return "Not sent" }
        // Then comes what the linked app says of it.
        let start = "Not sent · "
        return said.hasPrefix(start) ? String(said.dropFirst(start.count)) : said
    }

    private static func left(_ item: JSON) -> Bool { item.flag("sent") || item.object("status").flag("sent") }

    static func sign(_ item: JSON) -> Sign? {
        guard item.text("direction") == "out" else { return nil }
        switch outcome(item) {
        case "delivered": return item.flag("read") ? .read : .sent
        // Sent from another device or in the linked app. The state is only about fetching its file to this device, so the
        // library must say that it went out.
        case "waiting_for_you", "receiving", "received": return !left(item) ? nil : item.flag("read") ? .read : .sent
        // It arrived there. Only its file can't be fetched to this device.
        case "failed" where left(item): return item.flag("read") ? .read : .sent
        case "queued", "connecting", "offered", "sending", "accepted_by_owner": return left(item) ? .sent : .waiting
        default: return nil
        }
    }

    /// Whether it can't go out now. The words say what for.
    private static func waits(_ item: JSON) -> Bool {
        ["queued","connecting"].contains(outcome(item)) && !left(item) && item.object("status").text("label") != "Queued"
    }

    /// What a sign stands for, for the menu of a message. Nil where it is said under the message already.
    static func meaning(_ item: JSON) -> String? {
        guard let sign = sign(item), !waits(item) else { return nil }
        // There the library's words are about fetching the file to this device.
        if ["waiting_for_you","receiving","received","failed"].contains(outcome(item)) { return words(sign) }
        return item.object("status").text("label").nonempty ?? item.text("status_label").nonempty
    }

    private static func words(_ sign: Sign?) -> String { sign == .read ? "Read" : sign == .sent ? "Sent" : "Not sent yet" }

    // The library leaves the time out where one message soon follows another.
    static func time(_ item: JSON) -> String {
        if let label = item.text("time_label").nonempty { return label }
        guard let sent = (item["sent_ms"] as? NSNumber)?.doubleValue, sent > 0 else { return "" }
        return clock.string(from:Date(timeIntervalSince1970:sent / 1000))
    }
    private static let clock: DateFormatter = {
        let clock = DateFormatter()
        clock.locale = Locale(identifier:"en_US_POSIX")
        clock.dateFormat = "HH:mm"
        return clock
    }()

    /// [state]: what the library says about it in words.
    init(_ item: JSON, state: String) {
        sign = Self.sign(item)
        // That it wasn’t sent stands below the message.
        let said = !Self.failed(item) && (sign == nil || Self.waits(item)) ? state : ""
        words = [(item.flag("edited") ? "Edited" : "","Edited"),(said,said),(Self.time(item),"")].filter { !$0.0.isEmpty }
        meaning = Self.meaning(item) ?? Self.words(sign)
    }

    var isEmpty: Bool { sign == nil && words.isEmpty }

    /// Clear, for the room it needs at the end of a line. It stays in one piece.
    var room: Text {
        let text = "\u{a0}\u{a0}\u{a0}" + words.map(\.text).joined(separator:"\u{a0}\u{a0}").replacingOccurrences(of:" ",with:"\u{a0}")
            + (sign == nil ? "" : sign == .read ? "\u{a0}MMI" : "\u{a0}MI")
        return Text(verbatim:text).font(.caption2).foregroundColor(.clear).accessibilityLabel(Text(verbatim:""))
    }

    /// Words this long stand below the message instead.
    var isShort: Bool { words.reduce(0) { $0 + $1.text.count } <= 14 }

    struct Line: View {
        let end: MessageEnd
        @Environment(\.colorScheme) private var scheme

        var body: some View {
            // A whole sentence, such as why it wasn't sent, gets the width of the bubble. The time follows below it.
            let long = end.words.firstIndex { !$0.fixed.isEmpty && $0.text.count > 40 }
            VStack(alignment:.trailing,spacing:1) {
                if let long {
                    let word = end.words[long]
                    Text(verbatim:word.text).shown(ifFixed:word.fixed).fixedSize(horizontal:false,vertical:true)
                }
                line(end.words.indices.filter { $0 != long })
            }.font(.caption2).foregroundStyle(.secondary).accessibilityElement(children:.combine)
        }

        private func line(_ shown: [Int]) -> some View {
            HStack(spacing:3) {
                ForEach(shown,id:\.self) { at in
                    let word = end.words[at]
                    if word.fixed.isEmpty || word.fixed == "Edited" { Text(verbatim:word.text).shown() }
                    // The state can name the other person.
                    else { Text(verbatim:word.text).shown(ifFixed:word.fixed) }
                }
                if let sign = end.sign {
                    Group {
                        switch sign {
                        case .waiting: Image(systemName:"clock").font(.system(size:10))
                        case .sent: tick
                        case .read: ZStack(alignment:.leading) { tick; tick.padding(.leading,4.5) }
                        }
                    }.shown()
                        .foregroundStyle(sign == .waiting ? AnyShapeStyle(.secondary) : AnyShapeStyle(Color(uiColor:UIColor(rgb:scheme == .dark ? 0x7fc3ff : 0x3fae4b))))
                        .accessibilityLabel(end.meaning)
                }
            }
        }

        private var tick: some View { Tick().stroke(style:StrokeStyle(lineWidth:1.4,lineCap:.round,lineJoin:.round)).frame(width:10,height:7.5) }
    }

    private struct Tick: Shape {
        func path(in rect: CGRect) -> Path {
            Path {
                $0.move(to:CGPoint(x:rect.minX + 0.5,y:rect.minY + rect.height * 0.55))
                $0.addLine(to:CGPoint(x:rect.minX + rect.width * 0.36,y:rect.maxY - 0.5))
                $0.addLine(to:CGPoint(x:rect.maxX - 0.5,y:rect.minY + 0.5))
            }
        }
    }
}
