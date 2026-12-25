import SwiftUI

/// What can be put on a message.
enum Reactions {
    static let usual = ["👍","❤️","😂","😮","😢","🙏"]

    static func own(_ item: JSON) -> [String] { item.rows("reactions").filter { $0.flag("mine") }.map { $0.text("emoji") } }

    /// Without the sign that some apps leave out, "❤" and "❤️" are the same.
    private static func same(_ a: String, _ b: String) -> Bool { a == b || plain(a) == plain(b) }
    private static func plain(_ emoji: String) -> String { String(String.UnicodeScalarView(emoji.unicodeScalars.filter { $0.value != 0xfe0f })) }

    /// A double tap: puts the first reaction on a message, or takes it off again.
    static func first(_ item: JSON, _ choices: [String]?) -> String? {
        guard let emoji = usual.first(where:{ one in choices?.contains { same($0,one) } ?? true }) ?? choices?.first else { return nil }
        return own(item).contains { same($0,emoji) } ? "" : emoji
    }

    /// Over the menu of a message. [more] shows all the others.
    static func bar(_ item: JSON, _ choices: [String]?, more: @escaping () -> Void, react: @escaping (String) -> Void) -> UIMenu {
        let mine = own(item)
        let known = choices.map { all in usual.filter { one in all.contains { same($0,one) } } } ?? usual
        // Six are in sight, and the last of them leads to the others where there are any.
        let all = known.isEmpty ? Array((choices ?? []).prefix(6)) : known
        let quick = choices.map { every in every.allSatisfy { one in all.contains { same($0,one) } } } ?? false ? all : Array(all.prefix(5))
        let extra = mine.filter { own in own.count <= 4 && !quick.contains { same($0,own) } }.prefix(1)
        let others = choices.map { all in all.contains { one in !quick.contains { same($0,one) } } } ?? true
        var rows = (extra + quick.prefix(quick.count - (others && quick.count == 5 ? extra.count : 0))).map { emoji in
            let on = mine.contains { same($0,emoji) }
            return UIAction(title:emoji,image:picture(emoji),state:on ? .on : .off) { _ in react(on ? "" : emoji) }
        }
        if others {
            rows.append(UIAction(title:"More reactions",image:UIImage(systemName:"chevron.down.circle")) { _ in more() })
        }
        return UIMenu(options:[.displayInline,.displayAsPalette],children:rows)
    }

    private static var pictures = [String:UIImage]()
    private static func picture(_ emoji: String) -> UIImage {
        if let known = pictures[emoji] { return known }
        let text = NSAttributedString(string:emoji,attributes:[.font:UIFont.systemFont(ofSize:26)])
        let size = text.size()
        let image = UIGraphicsImageRenderer(size:size).image { _ in text.draw(at:.zero) }.withRenderingMode(.alwaysOriginal)
        pictures[emoji] = image
        return image
    }
}

/// Every emoji there is, or every one that the chat takes.
struct ReactionPicker: View {
    struct Target: Identifiable { let id: String; let choices: [String]? }
    let choices: [String]?
    let react: (String) -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var typed = ""
    @AppStorage("recentReactions") private var recent = ""
    /// They stay in their places while the page is open.
    @State private var before = [String]()

    var body: some View {
        NavigationStack {
            ScrollViewReader { proxy in
                ScrollView {
                    LazyVGrid(columns:[GridItem(.adaptive(minimum:44),spacing:2)],spacing:4) {
                        if let choices { cells(choices,"choices") }
                        else if !typed.trimmingCharacters(in:.whitespaces).isEmpty {
                            let found = EmojiList.search(typed)
                            if found.isEmpty { Section { } header: { NothingFound().padding(.top,20) } }
                            cells(found,"found")
                        } else {
                            if !before.isEmpty { Section { cells(before,"recent") } header: { title("Recently used") } }
                            ForEach(EmojiList.groups) { group in
                                Section { cells(group.emoji,group.name) } header: { title(group.name).id(group.id) }
                            }
                        }
                    }.padding(.horizontal,10).padding(.bottom,16)
                }
                .safeAreaInset(edge:.bottom,spacing:0) {
                    if choices == nil && typed.isEmpty {
                        HStack(spacing:0) {
                            ForEach(EmojiList.groups) { group in
                                Button { proxy.scrollTo(group.id,anchor:.top) } label: {
                                    Image(systemName:group.icon).shown().frame(maxWidth:.infinity,minHeight:44).contentShape(Rectangle())
                                }.buttonStyle(.plain).foregroundStyle(.secondary).accessibilityLabel(group.name)
                            }
                        }.padding(.horizontal,8).background(.bar)
                    }
                }
            }
            .screen("React").navigationBarTitleDisplayMode(.inline)
            .modifier(Searching(on:choices == nil,typed:$typed))
            .toolbar { ToolbarItem(placement:.cancellationAction) { Button(words:"Cancel") { dismiss() } } }
        }
        .presentationDetents([.medium,.large])
        .onAppear { before = recent.split(separator:" ").map(String.init) }
    }

    private struct Searching: ViewModifier {
        let on: Bool
        @Binding var typed: String
        func body(content: Content) -> some View {
            if on { content.searchable(text:$typed,placement:.navigationBarDrawer(displayMode:.always),prompt:Text(verbatim:"Search emoji")) } else { content }
        }
    }

    private func title(_ text: String) -> some View {
        Text(verbatim:text).shown().font(.footnote.weight(.semibold)).foregroundStyle(.secondary).frame(maxWidth:.infinity,alignment:.leading).padding(.top,10).padding(.leading,4)
    }

    private func cells(_ emoji: [String], _ place: String) -> some View {
        ForEach(emoji.map { Cell(id:place + $0,text:$0) }) { cell in
            Button {
                recent = ([cell.text] + before.filter { $0 != cell.text }).prefix(24).joined(separator:" ")
                dismiss()
                react(cell.text)
            } label: { Text(verbatim:cell.text).shown().font(.system(size:32)).frame(width:44,height:44).contentShape(Rectangle()) }.buttonStyle(.plain)
        }
    }
    private struct Cell: Identifiable { let id: String; let text: String }
}
