import SwiftUI

/// Somebody chosen from the list of members while writing. Two people can have the same name.
struct Mentioned: Codable, Equatable {
    let id: String
    let name: String

    /// As the library takes them. A group of SZ Chat’s own names people as its members are named.
    static func fields(_ people: [Mentioned], in text: String, of chat: String) -> [JSON] {
        let key = GroupChat.rawID(chat) == nil ? "id" : "conversation_id"
        return still(people,in:text).map { [key:$0.id,"name":$0.name] }
    }

    /// Those whose name still is in the text, in the order they are in it.
    static func still(_ people: [Mentioned], in text: String) -> [Mentioned] {
        var taken = [Range<String.Index>]()
        var found = [(Range<String.Index>, Mentioned)]()
        // “@Ann” is also the beginning of “@Anna”.
        for person in people.sorted(by:{ $0.name.count > $1.name.count }) {
            var from = text.startIndex
            while let range = text.range(of:"@" + person.name,range:from..<text.endIndex) {
                from = range.upperBound
                if taken.contains(where:{ $0.overlaps(range) }) { continue }
                taken.append(range)
                found.append((range,person))
                break
            }
        }
        return found.sorted { $0.0.lowerBound < $1.0.lowerBound }.map(\.1)
    }
}

/// The field one writes in: where its cursor is, and putting a word there.
final class FieldCursor {
    weak var field: UITextView?

    /// The text up to the cursor.
    func before(_ text: String) -> String {
        guard let field, field.text == text, let end = Range(field.selectedRange,in:text)?.lowerBound else { return text }
        return String(text[..<end])
    }

    /// The cursor stays behind what was put in. False when the field isn’t there.
    func replace(last count: Int, with words: String) -> Bool {
        guard let field, let end = field.selectedTextRange?.start,
              let start = field.position(from:end,offset:-count), let range = field.textRange(from:start,to:end) else { return false }
        field.replace(range,withText:words)
        return true
    }
}

/// The people of a group whose names fit what was typed after “@”.
struct MentionList: View {
    let people: [JSON]
    /// Names that more than one member has.
    var twice: Set<String> = []
    let choose: (JSON) -> Void
    @ScaledMetric private var line = 44.0

    var body: some View {
        ScrollView {
            LazyVStack(alignment:.leading,spacing:0) {
                ForEach(people.indices,id:\.self) { index in
                    let person = people[index]
                    Button { choose(person) } label: {
                        HStack(spacing:10) {
                            Avatar(row:["avatar":person.object("avatar")],size:30)
                            Text(verbatim:shown(person)).foregroundStyle(Color.primary).lineLimit(1)
                            Spacer(minLength:0)
                        }.padding(.horizontal,12).frame(height:line).contentShape(Rectangle())
                    }.buttonStyle(.plain)
                }
            }
        }
        .frame(height:line * min(Double(people.count),4.5))
        .background(.background,in:RoundedRectangle(cornerRadius:16)).clipShape(RoundedRectangle(cornerRadius:16))
    }

    /// Of two with the same name, those who aren’t friends show the sign that stands above their messages too.
    private func shown(_ person: JSON) -> String {
        let name = person.text("name")
        return twice.contains(name) ? person.text("mark").nonempty ?? name : name
    }

    static func twice(_ people: [JSON]) -> Set<String> {
        var seen = Set<String>()
        return Set(people.map { $0.text("name") }.filter { !seen.insert($0).inserted })
    }

    /// Names that begin with what was typed come first.
    static func matching(_ people: [JSON], _ term: String) -> [JSON] {
        let term = PickMatch.fold(term)
        var first = [JSON](), rest = [JSON]()
        for person in people where !person.flag("self") && !person.text("name").isEmpty {
            let name = PickMatch.fold(person.text("name"))
            if term.isEmpty || name.split(separator:" ").contains(where:{ $0.hasPrefix(term) }) { first.append(person) }
            else if name.contains(term) || SpokenNames.find(term[...],name) { rest.append(person) }
        }
        return first + rest
    }

    /// What was typed after the last @, or nil when no name is being typed. An address like name@site isn’t one.
    static func term(_ text: String) -> String? {
        guard let at = text.lastIndex(where:{ $0 == "@" || $0 == "＠" }) else { return nil }
        if at > text.startIndex {
            let before = text[text.index(before:at)]
            if before.isASCII && (before.isLetter || before.isNumber || "._-+".contains(before)) { return nil }
        }
        let name = text[text.index(after:at)...]
        return name.count <= 24 && !name.contains(where:\.isWhitespace) ? String(name) : nil
    }
}
