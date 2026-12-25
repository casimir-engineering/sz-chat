import SwiftUI

/// Somebody to write to.
struct ContactPerson: Identifiable, Equatable {
    /// The conversation with them.
    let id: String
    let name: String
    /// The linked app they are in; empty for SZ Chat’s own.
    let app: String
    /// What the list is sorted by, and the letter it stands under.
    let sound: String
    let letter: String

    init(id: String, name: String, app: String = "") {
        self.id = id
        self.name = name
        self.app = app
        // Chinese names go by how they are spoken.
        let trimmed = name.trimmingCharacters(in:.whitespacesAndNewlines)
        sound = PickMatch.fold(trimmed.applyingTransform(.mandarinToLatin,reverse:false) ?? trimmed)
        let first = sound.first.map(String.init)?.uppercased() ?? ""
        letter = first.first?.isLetter == true ? first : "#"
    }

    /// Friends in the list of chats: no groups, channels, requests or blocked people.
    static func friends(_ rows: [JSON]) -> [ContactPerson] {
        var seen = Set<String>()
        return sorted(rows.compactMap { row in
            let id = row.text("conversation_id")
            guard !id.isEmpty, id != "you", !LinkedChat.outside(id), GroupChat.rawID(id) == nil, !id.hasPrefix("request:"),
                  !["you","group"].contains(row.text("kind")), !row.flag("blocked"), row.object("waiting").text("kind") != "request",
                  row.text("request_direction").isEmpty, seen.insert(id).inserted else { return nil }
            return ContactPerson(id:id,name:row.text("title"))
        })
    }

    static func sorted(_ people: [ContactPerson]) -> [ContactPerson] {
        func place(_ one: ContactPerson) -> Int { one.letter == "#" ? 2 : one.letter.first?.isASCII == true ? 0 : 1 }
        return people.sorted { a,b in
            if place(a) != place(b) { return place(a) < place(b) }
            if a.letter != b.letter { return a.letter < b.letter }
            let order = a.sound.localizedStandardCompare(b.sound)
            return order == .orderedSame ? a.id < b.id : order == .orderedAscending
        }
    }
}

struct ContactLetter: Identifiable, Equatable {
    let id: String
    var people: [ContactPerson]
    static func groups(_ people: [ContactPerson]) -> [ContactLetter] {
        people.reduce(into:[]) { all,one in
            if all.last?.id == one.letter { all[all.count - 1].people.append(one) } else { all.append(ContactLetter(id:one.letter,people:[one])) }
        }
    }
}

/// The people in the linked apps, and the pictures the list of chats doesn’t have.
@MainActor final class ContactBook: ObservableObject {
    /// By app. One that hasn’t answered yet is missing.
    @Published private(set) var people = [String:[ContactPerson]]()
    @Published private(set) var failed = Set<String>()
    @Published private(set) var pictures = [String:JSON]()
    private var asked = Set<String>()

    private func call(_ name: String, _ fields: JSON) async -> JSON? {
        await withCheckedContinuation { done in
            Friends.shared.call(name,fields,showResultMessage:false,failure:{ _ in done.resume(returning:nil) }) { done.resume(returning:$0) }
        }
    }

    func load(_ apps: [String]) async {
        people = people.filter { apps.contains($0.key) }
        for app in apps {
            var found = [String:ContactPerson](), read = 0
            while true {
                let answer = await call("plugin_threads",["app_id":app,"offset":read])
                guard !Task.isCancelled else { return }
                guard let page = answer else { failed.insert(app); break }
                let rows = page.rows("threads")
                read += rows.count
                for row in rows where !row.flag("group") && !row.text("ref").isEmpty {
                    // A chat that moved meanwhile can be on two pages.
                    found[row.text("ref")] = ContactPerson(id:row.text("ref"),name:row.text("title"),app:app)
                }
                guard page.flag("more"), !rows.isEmpty else {
                    let next = ContactPerson.sorted(Array(found.values))
                    if people[app] != next { people[app] = next }
                    failed.remove(app)
                    break
                }
            }
        }
    }

    /// For another profile.
    func clear() {
        people = [:]
        failed = []
        pictures = [:]
        asked = []
    }

    /// Only for somebody on screen whose chat isn’t in the list.
    func picture(_ id: String) async {
        guard asked.insert(id).inserted else { return }
        let account = Friends.shared.folderAccount
        let answer = await call("person",["conversation_id":id])
        guard account == Friends.shared.folderAccount else { return }
        if let facts = answer {
            if !facts.object("avatar").isEmpty { pictures[id] = facts.object("avatar") }
        } else { asked.remove(id) }
    }
}

struct Contacts: View {
    /// The page stays while another main page is on screen. It asks for nothing then.
    var shown = true
    let go: (ChatDestination) -> Void
    @EnvironmentObject private var core: Friends
    @StateObject private var book = ContactBook()
    @State private var app: String?
    @State private var query = ""
    @State private var creating = false
    @State private var held: String?
    @Environment(\.accessibilityReduceMotion) private var reduced
    @Namespace private var underline

    /// People who want to be friends, without those who ask in a linked app.
    private var requests: [JSON] {
        core.personRows.filter { $0.text("request_direction") == "incoming" && $0.object("app").isEmpty && !LinkedChat.isRef($0.text("conversation_id")) }
    }

    private func request(_ row: JSON) -> some View {
        Button { go(ChatDestination(conversation:row.text("conversation_id"))) } label: {
            HStack(spacing:11) {
                Avatar(row:row,size:46)
                VStack(alignment:.leading,spacing:2) {
                    Text(verbatim:row.text("title")).fontWeight(.medium).lineLimit(1)
                    Text(verbatim:row.text("subtitle")).font(.subheadline).foregroundStyle(.secondary).lineLimit(1)
                }
                Spacer(minLength:0)
            }.contentShape(Rectangle())
        }.buttonStyle(.plain).listRowInsets(EdgeInsets(top:6,leading:16,bottom:6,trailing:16)).listRowSeparator(.hidden)
    }

    private struct Wanted: Equatable { let apps: [String]; let revision: Int?; let ready: Bool; let shown: Bool; let account: String }

    private var rows: [String:JSON] {
        Dictionary(core.list.rows("rows").map { ($0.text("conversation_id"),$0) }) { a,_ in a }
    }

    var body: some View {
        let friends = ContactPerson.friends(core.personRows)
        let apps = core.linkedApps
        let known = rows
        let words = query.trimmingCharacters(in:.whitespacesAndNewlines)
        Group {
            if !words.isEmpty { hits(words,friends,apps,known) }
            else {
                let chosen = apps.first { $0.id == app }
                people(chosen.map { book.people[$0.id] } ?? friends,chosen,known).id(chosen?.id ?? "")
            }
        }
        .safeAreaInset(edge:.top,spacing:0) { if !apps.isEmpty && words.isEmpty { tabs(apps,friends.count) } }
        .screen("Contacts").navigationBarTitleDisplayMode(.inline)
        .searchable(text:$query,placement:.navigationBarDrawer(displayMode:.always),prompt:Text(ScreenCover.own("Search contacts")))
        .coveredSheet(isPresented:$creating) { NewGroup { go(ChatDestination(conversation:$0)) } }
        .task(id:Wanted(apps:apps.map(\.id),revision:core.list["plugins_revision"] as? Int,ready:core.ready,shown:shown,account:core.folderAccount)) {
            guard core.ready, shown else { return }
            repeat {
                await book.load(apps.map(\.id))
                do { try await Task.sleep(for:.seconds(2)) } catch { return }
            } while !book.failed.isDisjoint(with:apps.map(\.id))
        }
        .onChange(of:core.folderAccount) { _,_ in query = ""; app = nil; book.clear() }
    }

    private func tabs(_ apps: [LinkedApp], _ friends: Int) -> some View {
        ScrollView(.horizontal) {
            HStack(spacing:21) {
                tab(nil,friends)
                ForEach(apps) { tab($0,book.people[$0.id]?.count) }
            }.padding(.horizontal)
        }.scrollIndicators(.hidden).frame(maxWidth:.infinity,alignment:.leading).background(.bar)
    }

    private func tab(_ one: LinkedApp?, _ count: Int?) -> some View {
        let active = app == one?.id
        return Button { withAnimation(reduced ? nil : .snappy(duration:0.22)) { app = one?.id } } label: {
            HStack(spacing:6) {
                if let one { AppIcon(name:one.name,size:20,icon:one.icon) }
                Text(verbatim:one?.name ?? "SZ Chat").foregroundStyle(active ? Color.accentColor : .secondary)
                if let count { Text(verbatim:String(count)).foregroundStyle(.secondary).fontWeight(.regular) }
            }
            .font(.subheadline.weight(.semibold)).frame(minHeight:44)
            .overlay(alignment:.bottom) {
                if active { Capsule().fill(.tint).frame(height:3).matchedGeometryEffect(id:"active",in:underline) }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel((one?.name ?? "SZ Chat") + (count.map { $0 == 1 ? ", 1 person" : ", \($0) people" } ?? ""))
        .accessibilityAddTraits(active ? .isSelected : [])
    }

    @ViewBuilder private func people(_ all: [ContactPerson]?, _ chosen: LinkedApp?, _ known: [String:JSON]) -> some View {
        if let all {
            let letters = ContactLetter.groups(all)
            // Few people need no strip of letters.
            let strip = all.count >= 20 && letters.count >= 4
            ScrollViewReader { proxy in
                List {
                    if chosen == nil {
                        NavigationLink { AddFriend() } label: { Label("Add friends",systemImage:"person.badge.plus").shown().foregroundStyle(.tint) }
                        if core.supportsGroups {
                            Button { creating = true } label: { Label("New group",systemImage:"person.3").shown() }.foregroundStyle(.tint)
                        }
                        let requests = requests
                        if !requests.isEmpty {
                            Words("Friend requests").font(.footnote.weight(.semibold)).foregroundStyle(.secondary).listRowSeparator(.hidden)
                            ForEach(requests.indices,id:\.self) { request(requests[$0]) }
                        }
                    } else if !all.isEmpty {
                        Words("People you have a chat with").font(.footnote).foregroundStyle(.secondary).listRowSeparator(.hidden)
                    }
                    if all.isEmpty { Words("No contacts yet").foregroundStyle(.secondary).frame(maxWidth:.infinity).padding(.vertical,24).listRowSeparator(.hidden) }
                    ForEach(letters) { letter in
                        ForEach(letter.people) { one in
                            HStack(spacing:8) {
                                Text(verbatim:one == letter.people.first ? letter.id : "").shown().font(.title3.weight(.medium))
                                    .foregroundStyle(.secondary).frame(width:26).accessibilityHidden(true)
                                row(one,known,marked:false)
                            }
                            .padding(.trailing,strip ? 14 : 0)
                            .listRowInsets(EdgeInsets(top:6,leading:8,bottom:6,trailing:16)).listRowSeparator(.hidden)
                        }
                    }
                }
                .listStyle(.plain)
                .overlay(alignment:.trailing) {
                    if strip {
                        LetterStrip(letters:letters.map(\.id)) { at in
                            held = at.map { letters[$0].id }
                            if let at, let first = letters[at].people.first { proxy.scrollTo(first.id,anchor:.top) }
                        }
                    }
                }
                .overlay {
                    if let held {
                        Text(verbatim:held).shown().font(.largeTitle.weight(.medium)).foregroundStyle(.white).frame(width:76,height:76)
                            .background(Color.accentColor,in:Circle()).allowsHitTesting(false).accessibilityHidden(true)
                    }
                }
            }
        } else if let chosen, book.failed.contains(chosen.id) {
            ContentUnavailableView("Couldn’t load these contacts.",systemImage:"person.crop.circle.badge.exclamationmark").shown()
        } else { ProgressView().frame(maxWidth:.infinity,maxHeight:.infinity) }
    }

    /// SZ Chat’s own people first, then the apps in the order of their tabs.
    @ViewBuilder private func hits(_ words: String, _ friends: [ContactPerson], _ apps: [LinkedApp], _ known: [String:JSON]) -> some View {
        let found = (friends + apps.flatMap { book.people[$0.id] ?? [] }).filter { PickMatch.matches(words,$0.name,$0.sound) }
        let asking = requests.filter { PickMatch.matches(words,$0.text("title")) }
        List {
            if found.isEmpty && asking.isEmpty { NothingFound().listRowSeparator(.hidden) }
            ForEach(asking.indices,id:\.self) { request(asking[$0]) }
            ForEach(found) { one in
                row(one,known,marked:true).listRowInsets(EdgeInsets(top:6,leading:16,bottom:6,trailing:16)).listRowSeparator(.hidden)
            }
        }.listStyle(.plain).scrollDismissesKeyboard(.immediately)
    }

    private func row(_ one: ContactPerson, _ known: [String:JSON], marked: Bool) -> some View {
        let listed = known[one.id]?.object("avatar") ?? [:]
        let app = core.linkedApps.first { $0.id == one.app }
        // In a linked app the list knows a picture only once it was fetched.
        let asks = listed.isEmpty || !one.app.isEmpty && listed.text("kind") != "image"
        let own = asks ? book.pictures[one.id] : nil
        let avatar = own ?? (listed.isEmpty ? ["initials":String(one.name.prefix(1)).uppercased()] : listed)
        return Button { go(ChatDestination(conversation:one.id,info:true)) } label: {
            HStack(spacing:11) {
                Avatar(row:["avatar":avatar,"app":app.map { ["name":$0.name,"icon":$0.icon] } ?? [:]],marked:marked,size:46)
                Text(verbatim:one.name).fontWeight(.medium).lineLimit(1)
                Spacer(minLength:0)
            }.contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .task(id:asks) { if asks { await book.picture(one.id) } }
    }
}

/// The letters at the right edge: a finger on them moves the list. VoiceOver has the search for that.
private struct LetterStrip: View {
    let letters: [String]
    let touch: (Int?) -> Void
    @State private var last: Int?

    var body: some View {
        GeometryReader { space in
            let height = min(18,space.size.height / CGFloat(max(1,letters.count)))
            // Where they don’t all fit some are left out; the finger still finds them.
            let step = max(1,Int((13 / max(1,height)).rounded(.up)))
            VStack(spacing:0) {
                ForEach(Array(letters.enumerated()),id:\.offset) { at,letter in
                    Text(verbatim:at % step == 0 ? letter : "").shown().font(.system(size:11,weight:.semibold)).foregroundStyle(.tint)
                        .frame(width:24,height:height)
                }
            }
            .contentShape(Rectangle())
            .gesture(DragGesture(minimumDistance:0).onChanged { drag in
                let at = min(letters.count - 1,max(0,Int(drag.location.y / height)))
                if at != last { last = at; touch(at) }
            }.onEnded { _ in last = nil; touch(nil) })
            .frame(maxWidth:.infinity,maxHeight:.infinity,alignment:.trailing)
        }
        .frame(width:24).padding(.vertical,8).accessibilityHidden(true)
    }
}
