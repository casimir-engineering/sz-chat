import SwiftUI

/// How somebody can be looked for in a linked app. An app that doesn’t say so has no such page.
struct ContactWays: Equatable {
    struct Way: Equatable, Identifiable {
        let id: String
        let label: String
    }
    let ways: [Way]

    init?(_ data: JSON) {
        ways = data.rows("by").compactMap { row in
            let by = row.text("by")
            return ["username","phone"].contains(by) ? Way(id:by,label:row.text("label")) : nil
        }
        guard !ways.isEmpty, Set(ways.map(\.id)).count == ways.count else { return nil }
    }
}

/// One tap, one request, however often the page is drawn meanwhile.
@MainActor private final class ContactRequest: ObservableObject {
    /// Whom the button was pressed for. It is gone from then on.
    @Published private(set) var pressed: String?
    @Published var problem: String?

    func add(_ found: String, _ app: String, greeting: String?, remark: String?, core: Friends) {
        guard pressed == nil, core.ready, !found.isEmpty else { return }
        pressed = found
        problem = nil
        var fields: JSON = ["app_id":app,"found_id":found,"request_id":UUID().uuidString.replacingOccurrences(of:"-",with:"").lowercased()]
        if let greeting = greeting?.nonempty { fields["greeting"] = greeting }
        if let remark = remark?.nonempty { fields["remark"] = remark }
        core.call("add_contact",fields,showResultMessage:false,failure:{ [weak self] error in
            guard let self, pressed == found else { return }
            problem = error.text("code") == "stale" ? "Nothing was sent. Search again." : error.text("message").nonempty ?? "That didn’t work. Search again."
        }) { _ in }
    }

    /// The page shows something else.
    func over() { pressed = nil; problem = nil }
}

/// Somebody new in a linked app: one search for exactly what was typed, at most one person, one button.
/// Only the person’s own finger gets here. What they type and whom they find is kept nowhere.
struct AddContact: View {
    let app: LinkedApp
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss
    @StateObject private var live = LiveView()
    @StateObject private var request = ContactRequest()
    @State private var way = ""
    @State private var name = ""
    @State private var number = ""
    @State private var country = CountryCode.here
    @State private var choosing = false
    @State private var asking = false
    @State private var problem: String?
    /// How the last search was made.
    @State private var searched: String?
    @State private var greeting = ""
    @State private var remark = ""
    /// The person whose chat is being opened.
    @State private var starting: JSON?
    @FocusState private var typing: Bool

    private struct Shown: Equatable { let state: String; let found: String }

    var body: some View {
        let page = live.data
        let ways = ContactWays(page)?.ways ?? app.adding?.ways ?? []
        let chosen = ways.first { $0.id == way } ?? ways.first
        let state = page.text("state")
        Form {
            if live.failed {
                Section {
                    Words("Couldn’t open this page.").foregroundStyle(.secondary)
                    Button(words:"Try again") { live.open("add_contact",["app_id":app.id],core:core) }
                }
            } else {
                if ways.count > 1 {
                    Section {
                        Picker(selection:Binding(get:{ chosen?.id ?? "" },set:{ way = $0; problem = nil })) {
                            ForEach(ways) { Text(verbatim:$0.label).tag($0.id) }
                        } label: { Words("Search by") }.pickerStyle(.segmented)
                    }.listRowInsets(EdgeInsets()).listRowBackground(Color.clear)
                }
                Section {
                    if chosen?.id == "phone" { phone } else { username(chosen?.label ?? "") }
                    if let problem { Text(verbatim:problem).font(.footnote).foregroundStyle(.secondary) }
                }
                // “Check the spelling” says nothing about a phone number.
                if !state.isEmpty && state != "idle", busy || searched == nil || searched == chosen?.id { result(page,state) }
            }
        }
        .screen("Add a contact in a linked app",title:"Add a contact in \(app.name)").navigationBarTitleDisplayMode(.inline)
        .coveredSheet(isPresented:$choosing) { CountryPicker(chosen:country) { next in
            // The country chosen last counts, not one in front of the number.
            if let written { number = written.rest }
            country = next
        } }
        .follows(live,"add_contact",["app_id":app.id],steady:true)
        .onChange(of:Shown(state:state,found:page.object("person").text("found_id"))) { old,now in
            asking = false
            if old.state == "found" && now.state == "sending" { return }
            request.over()
            if old.found != now.found && !now.found.isEmpty { greeting = ""; remark = "" }
        }
        .onChange(of:core.linkedApps.contains { $0.id == app.id }) { _,here in if !here { dismiss() } }
        .onChange(of:core.folderAccount) { _,_ in dismiss() }
        .task(id:starting == nil ? -1 : core.list["plugins_revision"] as? Int ?? 0) { await look() }
    }

    private func username(_ label: String) -> some View {
        HStack {
            TextField(text:$name) { Text(verbatim:label) }
                .textInputAutocapitalization(.never).keyboardType(.asciiCapable).modifier(Typed(typing:$typing,search:search))
                .onChange(of:name) { _,text in let line = OneLine.of(text,max:64); if line != text { name = line } }
            searchButton(!name.trimmingCharacters(in:.whitespacesAndNewlines).isEmpty)
        }
    }

    /// The country somebody wrote in front of the number, with +. It stays in the field: taking it out while they type would lose digits.
    private var written: (country: CountryCode, rest: String)? { CountryCode.split(number,now:country) }

    /// Nil while it can’t be one, also with a + that no country has.
    private var dialled: (country: CountryCode, number: String)? {
        let plus = number.contains { "+＋".contains($0) }
        guard let country = plus ? written?.country : country else { return nil }
        let rest = plus ? written?.rest ?? "" : number
        return rest.contains(where:\.isNumber) ? (country,rest) : nil
    }

    @ViewBuilder private var phone: some View {
        Button { choosing = true } label: {
            HStack {
                if let country { Text(verbatim:country.name).foregroundStyle(Color.primary) } else { Words("Choose the country") }
                Spacer()
                Image(systemName:"chevron.up.chevron.down").shown().font(.footnote).foregroundStyle(.secondary)
            }
        }.accessibilityLabel(country.map { "Country, \($0.name)" } ?? "Choose the country")
        HStack {
            if let country, !number.contains(where:{ "+＋".contains($0) }) { Text(verbatim:"+" + country.code).foregroundStyle(.secondary) }
            TextField(text:$number) { Words("Phone number") }
                .keyboardType(.phonePad).modifier(Typed(typing:$typing,search:search))
                .onChange(of:number) { _,text in
                    let line = OneLine.of(text,max:64)
                    if line != text { number = line }
                    else if let written { country = written.country }
                }
            searchButton(dialled != nil)
        }
    }

    private var busy: Bool { asking || pressed || ["searching","sending"].contains(live.data.text("state")) }
    /// The button was pressed, and the page doesn’t say yet what came of it.
    private var pressed: Bool { request.pressed != nil && request.problem == nil }

    private func searchButton(_ ready: Bool) -> some View {
        Button(words:"Search",action:search).buttonStyle(.borderless).disabled(!ready || busy || live.data.isEmpty || !core.ready)
    }

    /// Only from the button and the return key.
    private func search() {
        let ways = ContactWays(live.data)?.ways ?? []
        guard let by = (ways.first { $0.id == way } ?? ways.first)?.id, !busy, core.ready else { return }
        var fields: JSON = ["app_id":app.id,"by":by]
        if by == "phone" {
            guard let dialled else { return }
            fields["country"] = dialled.country.code
            fields["value"] = dialled.number
        } else {
            let text = name.trimmingCharacters(in:.whitespacesAndNewlines)
            guard !text.isEmpty else { return }
            fields["value"] = text
        }
        typing = false
        asking = true
        let before = searched
        searched = by
        problem = nil
        starting = nil
        request.over()
        core.call("find_contact",fields,showResultMessage:false,failure:{ error in
            asking = false
            searched = before
            // The page already shows what is under way.
            guard error.text("code") != "busy" else { return }
            problem = error.text("message").nonempty ?? "Couldn’t search. Try again."
        }) { _ in asking = false }
    }

    @ViewBuilder private func result(_ page: JSON, _ state: String) -> some View {
        let person = page.object("person"), title = page.text("title"), text = page.text("text")
        let someone = person.text("name")
        // Gone with the tap, not only when the answer comes.
        let actions = page.rows("actions").filter {
            let action = $0.text("action")
            return ["add_contact","message","show_needs_you"].contains(action) && !$0.text("label").isEmpty && (action != "add_contact" || request.pressed == nil)
        }
        let adds = state == "found" && actions.contains { $0.text("action") == "add_contact" }
        Section {
            VStack(spacing:10) {
                if !person.isEmpty {
                    Avatar(row:["avatar":person.object("avatar"),"title":someone],size:84)
                    Text(name:someone).font(.title3.weight(.medium))
                    if let line = person.text("line").nonempty { Text(verbatim:line).foregroundStyle(.secondary) }
                }
                if ["searching","sending"].contains(state) || state == "found" && pressed { ProgressView() }
                if !title.isEmpty { Text(verbatim:title).font(.headline) }
                if !text.isEmpty { Text(verbatim:text).foregroundStyle(.secondary) }
            }
            .multilineTextAlignment(.center).frame(maxWidth:.infinity).padding(.vertical,6)
            .accessibilityElement(children:.combine).listRowSeparator(.hidden)
            if adds {
                let own = page.object("greeting"), called = page.object("remark")
                if !own.isEmpty { Extra(label:Text("Message to \(someone) (optional)"),below:own.text("text"),max:own["max"] as? Int ?? 0,text:$greeting) }
                if !called.isEmpty { Extra(label:Text("Your own name for \(someone) (optional)"),below:"Only you see it.",max:called["max"] as? Int ?? 0,text:$remark) }
            }
            if let problem = request.problem { Text(verbatim:problem).foregroundStyle(.secondary).frame(maxWidth:.infinity).multilineTextAlignment(.center) }
            ForEach(actions.indices,id:\.self) { at in
                let action = actions[at]
                Button { press(action.text("action"),page) } label: {
                    Group {
                        if starting != nil && action.text("action") == "message" { ProgressView() } else { Text(verbatim:action.text("label")) }
                    }.frame(maxWidth:.infinity)
                }
                .buttonStyle(.borderedProminent).controlSize(.large).disabled(!core.ready || asking || starting != nil)
                .listRowSeparator(.hidden)
            }
        }
    }

    private func press(_ action: String, _ page: JSON) {
        switch action {
        case "add_contact":
            typing = false
            // What stands on the page at the tap: a field that isn’t there says nothing.
            request.add(page.object("person").text("found_id"),app.id,
                        greeting:page.object("greeting").isEmpty ? nil : greeting.trimmingCharacters(in:.whitespacesAndNewlines),
                        remark:page.object("remark").isEmpty ? nil : remark.trimmingCharacters(in:.whitespacesAndNewlines),core:core)
        case "show_needs_you":
            dismiss()
            core.appLaunch = app.id
        case "message":
            let who = page.object("message")
            guard starting == nil, !who.text("conversation_id").isEmpty else { return }
            starting = who
            request.problem = nil
            core.call("start_chat",["conversation_id":who.text("conversation_id"),"member_id":who.text("member_id")],showResultMessage:false,
                      failure:{ _ in failed() }) { open($0) }
        default: break
        }
    }

    private func failed(_ words: String? = nil) {
        guard starting != nil else { return }
        starting = nil
        request.problem = words ?? "Couldn’t open the chat. Try again."
    }

    private func open(_ reply: JSON) {
        guard starting != nil, let chat = reply.text("conversation_id").nonempty else { return }
        starting = nil
        dismiss()
        core.alertDestination.send(chat)
    }

    /// The app over there makes the chat; it opens as soon as it is there.
    private func look() async {
        guard let who = starting else { return }
        do { try await Task.sleep(for:.milliseconds(500)) } catch { return }
        guard core.ready, starting != nil else { return }
        core.call("person",["conversation_id":who.text("conversation_id"),"member_id":who.text("member_id")],showResultMessage:false,failure:{ _ in }) { facts in
            if let error = facts.text("error").nonempty { failed(error) } else { open(facts) }
        }
    }
}

/// Nothing is offered for these fields and nothing is remembered of them.
private struct Typed: ViewModifier {
    var typing: FocusState<Bool>.Binding
    let search: () -> Void
    func body(content: Content) -> some View {
        // An empty kind keeps the system from guessing one and offering the person’s own number or contacts.
        content.textContentType(UITextContentType(rawValue:"")).autocorrectionDisabled().submitLabel(.search).onSubmit(search).focused(typing)
    }
}

/// What was pasted, as the library takes it: numbers from a contact list often have invisible marks for the direction of writing around them.
private enum OneLine {
    /// As the other side counts them.
    static func length(_ text: String) -> Int { text.unicodeScalars.count }

    static func of(_ text: String, max: Int) -> String {
        var line = ""
        for one in text.unicodeScalars {
            switch one.value {
            case 0x061C, 0x200E, 0x200F, 0x202A...0x202E, 0x2066...0x2069: break
            case 0...0x1F, 0x7F...0x9F, 0x2028, 0x2029: line.unicodeScalars.append(" ")
            default: line.unicodeScalars.append(one)
            }
        }
        while max > 0 && length(line) > max { line.removeLast() }
        return line
    }
}

private struct Extra: View {
    let label: Text
    let below: String
    let max: Int
    @Binding var text: String

    var body: some View {
        VStack(alignment:.leading,spacing:6) {
            label.font(.footnote).foregroundStyle(.secondary)
            TextField(text:$text,axis:.vertical) { Text(verbatim:"") }.lineLimit(1...4).accessibilityLabel(label)
                .padding(.horizontal,12).padding(.vertical,9).background(Color(uiColor:.tertiarySystemFill),in:RoundedRectangle(cornerRadius:10))
                .onChange(of:text) { _,next in
                    let short = OneLine.of(next,max:max)
                    if short != next { text = short }
                }
            if max > 0 && OneLine.length(text) > max - 10 { Text(verbatim:"\(OneLine.length(text))/\(max)").font(.footnote.monospacedDigit()).foregroundStyle(.secondary) }
            if !below.isEmpty { Text(verbatim:below).font(.footnote).foregroundStyle(.secondary) }
        }.listRowSeparator(.hidden)
    }
}

private struct CountryPicker: View {
    let chosen: CountryCode?
    let choose: (CountryCode) -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var query = ""
    @State private var all = CountryCode.all.map { ($0,$0.name) }.sorted { $0.1.localizedStandardCompare($1.1) == .orderedAscending }.map(\.0)

    var body: some View {
        let digits = query.filter(\.isNumber)
        let shown = query.isEmpty ? all : digits.isEmpty ? all.filter { PickMatch.matches(query,$0.name) } : all.filter { $0.code.hasPrefix(digits) }
        NavigationStack {
            List(shown) { one in
                Button { choose(one); dismiss() } label: {
                    HStack {
                        Text(verbatim:one.name)
                        Spacer()
                        Text(verbatim:"+" + one.code).foregroundStyle(.secondary)
                        if one == chosen { Image(systemName:"checkmark").shown().foregroundStyle(.tint) }
                    }.contentShape(Rectangle())
                }.buttonStyle(.plain).accessibilityAddTraits(one == chosen ? .isSelected : [])
            }
            .overlay { if shown.isEmpty { NothingFound() } }
            .searchable(text:$query,placement:.navigationBarDrawer(displayMode:.always))
            .screen("Country").navigationBarTitleDisplayMode(.inline)
            .toolbar { Button(words:"Cancel") { dismiss() } }
        }
    }
}
