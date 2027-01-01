import SwiftUI

/// What can be put on a message.
enum Reactions {
    static let usual = ["👍","❤️","😂","😮","😢","🙏"]

    static let deviceLabel = "Only on this device"

    struct Change {
        let emoji: String
        let local: Bool

        var fields: JSON { local ? ["emoji":emoji, "local":true] : ["emoji":emoji] }
    }

    /// Keep the scope chosen when the menu opened, even if the chat gains support while it is open.
    struct Target: Identifiable {
        let id: String
        let choices: [String]?
        let local: Bool
        let mine: [String]
        let quick: [String]

        init(_ item: JSON, _ features: ChatFeatures) {
            id = item.text("item_id")
            choices = features.reactions
            local = features.localReactions
            mine = item.rows("reactions").filter { $0.flag("mine") && $0.flag("local") == features.localReactions }.map { $0.text("emoji") }
            let favorites = features.channel ? ["👀","✅","👍","❤️","😂","🎉"] : usual
            if let choices = features.reactions {
                // Pass on the exact spelling offered by the app, including its emoji presentation selector.
                let offered = favorites.compactMap { one in choices.first { same($0,one) } }
                quick = offered.isEmpty ? Array(choices.prefix(6)) : offered
            } else { quick = favorites }
        }

        func selected(_ emoji: String) -> Bool { mine.contains { same($0,emoji) } }

        func toggle(_ emoji: String) -> Change {
            Change(emoji:selected(emoji) ? "" : emoji, local:local)
        }

        var first: Change? { quick.first.map(toggle) }
    }

    struct Actions {
        let target: Target
        let apply: (Change) -> Void

        func doubleTap() {
            guard let first = target.first else { return }
            UIImpactFeedbackGenerator(style:.light).impactOccurred()
            apply(first)
        }

        func change(_ row: JSON) -> Change? {
            let mine = row.flag("mine")
            if row.flag("local") {
                // A local chip can still be removed after a linked app starts accepting shared reactions.
                return mine ? Change(emoji:"",local:true) : nil
            }
            let emoji = row.text("emoji")
            guard !target.local, mine || target.choices?.contains(emoji) != false else { return nil }
            return Change(emoji:mine ? "" : emoji,local:false)
        }
    }

    /// Without the sign that some apps leave out, "❤" and "❤️" are the same.
    private static func same(_ a: String, _ b: String) -> Bool { a == b || plain(a) == plain(b) }
    private static func plain(_ emoji: String) -> String { String(String.UnicodeScalarView(emoji.unicodeScalars.filter { $0.value != 0xfe0f })) }

    /// At most six buttons, including the one that opens the full picker.
    static func bar(_ target: Target, more: @escaping () -> Void, react: @escaping (Change) -> Void) -> UIMenu {
        let others = target.choices?.contains { one in !target.quick.contains { same($0,one) } } ?? true
        let limit = others ? 5 : 6
        var quick = Array(target.quick.prefix(limit))
        if let extra = target.mine.first(where:{ own in own.count <= 4 && !quick.contains { same($0,own) } }) {
            quick.insert(extra, at:0)
            quick = Array(quick.prefix(limit))
        }
        var rows = quick.map { emoji in
            UIAction(title:emoji,image:picture(emoji),state:target.selected(emoji) ? .on : .off) { _ in react(target.toggle(emoji)) }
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
    let target: Reactions.Target
    private var choices: [String]? { target.choices }
    let react: (Reactions.Change) -> Void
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
            .safeAreaInset(edge:.top,spacing:0) {
                if target.local {
                    Label(Reactions.deviceLabel,systemImage:"iphone").font(.footnote).foregroundStyle(.secondary)
                        .frame(maxWidth:.infinity).padding(.vertical,6).background(.bar)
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
            let selected = target.selected(cell.text)
            Button {
                if !selected { recent = ([cell.text] + before.filter { $0 != cell.text }).prefix(24).joined(separator:" ") }
                dismiss()
                react(target.toggle(cell.text))
            } label: {
                Text(verbatim:cell.text).shown().font(.system(size:32)).frame(width:44,height:44)
                    .background(selected ? Color.accentColor.opacity(0.2) : .clear, in:Circle()).contentShape(Rectangle())
            }.buttonStyle(.plain).accessibilityAddTraits(selected ? .isSelected : [])
        }
    }
    private struct Cell: Identifiable { let id: String; let text: String }
}

/// A double tap must not also open or download the picture.
struct MediaTap<Label: View>: View {
    let react: Reactions.Actions?
    let open: () -> Void
    @ViewBuilder let label: () -> Label

    var body: some View {
        if let react {
            label()
                .gesture(TapGesture(count:2).exclusively(before:TapGesture()).onEnded { outcome in
                    switch outcome {
                    case .first: react.doubleTap()
                    case .second: open()
                    }
                })
                .accessibilityElement(children:.combine).accessibilityAddTraits(.isButton)
                .accessibilityAction(.default,open)
        } else {
            Button(action:open,label:label)
        }
    }
}

struct ReactionChips: View {
    let item: JSON
    let react: Reactions.Actions?
    var album = false

    var body: some View {
        if album {
            ScrollView(.horizontal,showsIndicators:false) {
                HStack(spacing:3) { chips }
            }.fixedSize(horizontal:false,vertical:true).padding(4)
        } else {
            WrappingRow(gap:5) { chips }
        }
    }

    @ViewBuilder private var chips: some View {
        let rows = item.rows("reactions")
        ForEach(rows.indices,id:\.self) { index in chip(rows[index]) }
    }

    private func chip(_ row: JSON) -> some View {
        let mine = row.flag("mine"), local = row.flag("local")
        let count = row["count"] as? Int ?? 1
        let words = row.text("emoji") + (count > 1 ? " \(count)" : "")
        let choice = react?.change(row)
        let fill = mine ? Color.accentColor.opacity(0.28) : Color.secondary.opacity(0.16)
        return Button {
            if let choice { react?.apply(choice) }
        } label: {
            HStack(spacing:4) {
                Text(verbatim:words)
                if local {
                    if album { Image(systemName:"iphone") }
                    else { Text(verbatim:Reactions.deviceLabel) }
                }
            }.font(.caption).lineLimit(1)
                .foregroundStyle(album ? Color.white : Color.primary)
                .padding(.horizontal,album ? 6 : 8).padding(.vertical,5)
                .background(album ? Color.black.opacity(0.65) : fill,in:Capsule())
        }
        .buttonStyle(.plain).disabled(choice == nil)
        .accessibilityLabel(words + (local ? ", " + Reactions.deviceLabel : ""))
        .accessibilityAddTraits(mine ? .isSelected : [])
    }
}
