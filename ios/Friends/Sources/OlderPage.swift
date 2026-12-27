import SwiftUI

/// “Bring older messages”: from the phone that has them, over the home network, to the computer that runs the app.
struct OlderPage: View {
    let start: OlderStart
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss
    @Environment(\.openURL) private var openURL
    @Environment(\.scenePhase) private var phase
    @StateObject private var look = OlderLook()
    /// What the person is at while nothing runs, or before a new start.
    private enum Step: Equatable { case intro, checks, stuck }
    @State private var step: Step?
    @State private var way: OlderImport.Way = .wifi
    @State private var chat = ""
    /// The run begun here. Until the list has it, the page of the start stays.
    @State private var begun = ""
    @State private var opened = ""
    @State private var missing = false
    @State private var waitingSince = Date()

    private var row: OlderImport? { core.older(start.app) }
    private var app: LinkedApp? { core.linkedApps.first { $0.id == start.app } }
    private var name: String { app?.name ?? row?.name ?? "" }

    private enum Face: Equatable { case intro, checks, hotspot, other, ready, stuck, run(OlderImport.Phase) }

    private func face(_ row: OlderImport) -> Face {
        if let step {
            switch step {
            case .intro: return .intro
            case .stuck: return .stuck
            case .checks:
                if look.ready { return .ready }
                let missing = look.checks.last { $0.state == .missing }?.id
                // While it changes to the hotspot, the computer is away for a moment.
                if way == .hotspot, missing == nil || ["joined","computer"].contains(missing) { return .hotspot }
                if way == .other, look.checks.last?.id == "other_phone" { return .other }
                return .checks
            }
        }
        return row.open ? .run(row.phase) : .intro
    }

    private func question(_ row: OlderImport) -> OlderLook.Question? {
        let face = face(row)
        if step == .checks { return .init(app:row.app,chat:chat,way:way,first:row.nextIsFirst) }
        guard case .run(let phase) = face, [.running,.quiet,.reading].contains(phase) else { return nil }
        return .init(app:row.app,chat:"",way:nil,first:row.first)
    }

    var body: some View {
        NavigationStack {
            Group {
                if let row {
                    let face = face(row), question = question(row)
                    ScrollView {
                        VStack(alignment:.leading,spacing:12) { page(row,face) }
                            .frame(maxWidth:.infinity,alignment:.leading).padding(20)
                    }
                    .task(id:question) { if let question { await look.ask(question,core:core) { phase == .active } } }
                    .onChange(of:row.phase) { _,_ in follow(row) }
                    .onChange(of:row.id) { _,_ in follow(row) }
                    .onChange(of:row.refused) { _,_ in follow(row) }
                    .onChange(of:look.checks) { _,checks in turn(row,checks) }
                } else { ContentUnavailableView { Words("Older messages can’t be brought now.") } }
            }
            .screen("Bring older messages").navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement:.cancellationAction) { Button(words:"Close") { dismiss() } } }
        }
        .onAppear {
            guard chat.isEmpty, !start.chat.isEmpty else { return }
            chat = start.chat
            // It is about this chat, not about how an earlier run ended.
            if let row, [.done,.expired,.interrupted].contains(row.phase) { step = .intro }
        }
        .onChange(of:phase) { _,now in if now == .active { look.phone.lookAgain() } }
        .onChange(of:core.ready) { _,ready in if !ready, look.lost() { step = nil } }
        .onDisappear { look.phone.stop() }
        .onChange(of:app == nil) { _,gone in if gone { dismiss() } }
        .onChange(of:core.folderAccount) { _,_ in dismiss() }
        .modifier(LeftNetwork(phone:look.phone,run:row,active:phase == .active))
    }

    /// What the computer says about the run that was begun here.
    private func follow(_ row: OlderImport) {
        // The phone came back in time, or another device began.
        if [.running,.quiet].contains(row.phase) { step = nil }
        guard !begun.isEmpty else { return }
        if row.refused == begun { check(); look.problem = "It didn’t start. Try again."; return }
        guard row.id == begun, row.phase != .none else { return }
        step = nil
        guard row.phase == .waiting, opened != row.id, row.way != .other else { return }
        opened = row.id
        // From the background iOS opens nothing. The page has a button for it.
        if phase == .active { open(row) }
    }

    /// The first way that is left when the Wi-Fi keeps the two apart.
    private func turn(_ row: OlderImport, _ checks: [OlderCheck]) {
        guard step == .checks, checks.last?.id == "kept_apart", checks.last?.state == .missing else { return }
        if way == .wifi && row.ways.contains(.hotspot) { check(.hotspot) } else { step = .stuck }
    }

    private func open(_ row: OlderImport) {
        guard let door = row.door else { return }
        openURL(door) { there in if !there && phase == .active { missing = true } }
    }

    private func check(_ next: OlderImport.Way? = nil) {
        if let next { way = next }
        look.reset()
        missing = false
        begun = ""
        waitingSince = Date()
        step = .checks
    }

    private func again(_ row: OlderImport) {
        if row.phase != .ended { core.seenOlder(row.app,row.id) }
        chat = row.chat
        anew(row)
    }

    /// The checks are about this phone. After a run from another one the person says first where the app is.
    private func anew(_ row: OlderImport) {
        if row.way == .other || OlderRuns.isHere(row.id) { check(row.way) } else { step = .intro }
    }

    private func close(_ row: OlderImport) {
        core.seenOlder(row.app,row.id)
        dismiss()
    }

    private func title(_ chat: String) -> String {
        core.linkedRows.first { $0.text("conversation_id") == chat }?.text("title") ?? ""
    }

    // MARK: The pages

    @ViewBuilder private func page(_ row: OlderImport, _ face: Face) -> some View {
        switch face {
        case .intro: intro(row)
        case .checks: checks(row)
        case .hotspot: hotspot(row)
        case .other: other(row)
        case .ready: ready(row)
        case .stuck: stuck(row)
        case .run(let phase): run(row,phase)
        }
    }

    @ViewBuilder private func intro(_ row: OlderImport) -> some View {
        let first = row.nextIsFirst
        if row.ways.isEmpty {
            Head("Older messages stay on your phone")
            Words("They can only be copied to a computer near your phone. Your server is somewhere else.")
            Words("New messages keep arriving here.")
            OlderMain("OK") { dismiss() }
        } else {
            let here = row.ways.contains(.wifi)
            Head("From your phone to SZ Chat")
            let one = title(chat), phone = here ? "this phone" : "your phone"
            if one.isEmpty { Text(verbatim:"\(name) on \(phone) copies them to \(row.place). Then the newest of each chat appear here. They all stay on your phone too.") }
            else { Text(verbatim:"\(name) on \(phone) copies the chat “\(one)” to \(row.place). Then its newest messages appear here. It stays on your phone too.") }
            if first && chat.isEmpty {
                Words("You begin with one short chat, to see that it works. All the others can take long: choose a time when you don’t need this phone, and plug it in.")
            } else if chat.isEmpty { Words("This can take long: choose a time when you don’t need this phone, and plug it in.") }
            Words("While it copies, new messages and your answers in this tab wait. They follow afterwards.")
            if row.needsChat && first { OlderFirstChat(app:row.app,chat:$chat) }
            // iOS asks only once, mostly when SZ Chat is opened for the first time.
            if here { Words("If your iPhone asks whether SZ Chat may find devices on your network, tap Allow.").foregroundStyle(.secondary) }
            OlderMain("Check if everything is ready") { check(here ? .wifi : row.ways[0]) }.disabled(row.needsChat && first && chat.isEmpty)
            if here && row.ways.contains(.other) { Second { check(.other) } label: { Text(verbatim:"\(name) is on another phone") } }
        }
    }

    @ViewBuilder private func checks(_ row: OlderImport) -> some View {
        if look.checks.isEmpty { OlderMark(.looking) { Words("Checking") } }
        ForEach(look.checks) { one in OlderCheckRow(check:one,row:row,name:name) }
        if let bad = look.checks.last, bad.state == .missing {
            if bad.id == "may_look", let settings = URL(string:UIApplication.openSettingsURLString) { OlderMain("Open Settings") { openURL(settings) } }
            if bad.id == "other_network" && row.ways.contains(.hotspot) { Second { check(.hotspot) } label: { Words("It is the right one") } }
            if bad.id == "chat" { OlderMain("Choose a chat") { step = .intro } }
            else { Words("Continues by itself once this is done.").font(.footnote).foregroundStyle(.secondary) }
        }
    }

    @ViewBuilder private func hotspot(_ row: OlderImport) -> some View {
        Head("Use your phone’s hotspot")
        Words("This Wi-Fi seems to keep your phone and computer apart. Guest Wi-Fi often does.")
        OlderSteps(lines:["Turn on the hotspot on this phone: Settings › Personal Hotspot › Allow Others to Join","On your computer, join it like any Wi-Fi"],own:true)
        OlderMark(.looking) { Words("Waiting for your computer to join") }
        Words("The copy itself uses no mobile data. Other things your computer does online will.").font(.footnote).foregroundStyle(.secondary)
        Words("If a VPN is on, turn it off until the copying is over, and check the Wi-Fi again.").font(.footnote).foregroundStyle(.secondary)
        Second { check(.wifi) } label: { Words("Check the Wi-Fi again") }
        Second { step = .stuck } label: { Words("My computer can’t join it") }
    }

    @ViewBuilder private func stuck(_ row: OlderImport) -> some View {
        Head("Not on this Wi-Fi")
        Words("It seems to keep your iPhone and your computer apart. Try again when both are on another Wi-Fi, for example at home. If a VPN is on, turn it off first.")
        Words("New messages keep arriving.")
        OlderMain("OK") { dismiss() }
    }

    @ViewBuilder private func other(_ row: OlderImport) -> some View {
        Head("Take the other phone")
        Text(verbatim:"Join the Wi-Fi at the place where \(row.place) is. Then scan this with its camera app, not with \(name) or SZ Chat.")
        if let page = look.checks.last?.page, !page.isEmpty { OlderCode(text:page) }
        TimelineView(.periodic(from:.now,by:5)) { time in
            OlderMark(.looking) {
                if time.date.timeIntervalSince(waitingSince) > 30 {
                    Text("Nothing yet. Does the other phone show an error? Then it isn’t on the same Wi-Fi as \(row.place), or a VPN is on. Change that and scan again.").shown()
                } else { Words("Waiting for the other phone") }
            }
        }
        Second { step = .intro } label: { Words("Cancel") }
    }

    /// Kept plain: how the other app asks was not seen yet. The steps are its own.
    @ViewBuilder private func ready(_ row: OlderImport) -> some View {
        let there = way == .other, first = row.nextIsFirst
        OlderMark(.ok) { Text(there ? "The other phone reaches \(row.place)" : "Everything is ready").shown() }
        if !first && chat.isEmpty {
            if there {
                Words("Before you start, set that phone so that it doesn’t lock. On an iPhone: Settings › Display & Brightness › Auto-Lock › Never. On others: Settings › Display › Screen timeout, the longest time. Set it back afterwards.")
            } else { Words("Before you start, set this phone so that it doesn’t lock: Settings › Display & Brightness › Auto-Lock › Never. Set it back afterwards.") }
        }
        let steps = look.now?.steps ?? row.steps
        if !steps.isEmpty {
            Text(verbatim:there ? "Open \(name) on the other phone now. There you will:" : "What you will do in \(name):")
            OlderSteps(lines:steps)
        }
        if let problem = look.problem { Text(verbatim:problem).shown().foregroundStyle(.red) }
        let busy = look.starting || !begun.isEmpty
        Button { look.start(.init(app:row.app,chat:chat,way:way,first:first),core:core,busy:{ step = nil }) { begun = $0; follow(self.row ?? row) } } label: {
            Text(verbatim:there ? "\(name) is open: start" : row.door == nil ? "Start" : "Start and open \(name)")
                .opacity(busy ? 0 : 1).overlay { if busy { ProgressView().controlSize(.regular) } }
                .fontWeight(.semibold).frame(maxWidth:.infinity)
        }.buttonStyle(.borderedProminent).controlSize(.large).disabled(busy)
        Words("After that you have about 3 minutes for the first steps.").font(.footnote).foregroundStyle(.secondary)
    }

    @ViewBuilder private func run(_ row: OlderImport, _ phase: OlderImport.Phase) -> some View {
        // Begun on another device, it is another phone from here.
        let here = row.way != .other && OlderRuns.isHere(row.id)
        let now = look.now.flatMap { $0.id == row.id && $0.phase == row.phase ? $0 : nil } ?? row
        switch phase {
        case .none: EmptyView()
        case .checking: OlderMark(.looking) { Text("Asking \(row.place)").shown() }
        case .waiting:
            OlderMark(.looking) { Text(verbatim:here ? "Waiting for you in \(name)" : "Waiting for you in \(name) on the other phone") }
            if !row.steps.isEmpty { OlderSteps(lines:row.steps) }
            if missing { Text(verbatim:"\(name) isn’t on this phone. Open it on the phone that has it.") }
            else if here && row.door != nil { OlderMain(name:"Open \(name)") { open(row) } }
            if !row.help.isEmpty { OlderHelp(lines:row.help) }
            Second { dismiss() } label: { Words("Not now") }
        case .running,.quiet: copying(row,now,here)
        case .interrupted,.expired: stopped(row,here)
        case .ended:
            // Its words wait for the first real try.
            Text(verbatim:"Does \(name) say it is finished?").font(.title2.bold()).accessibilityAddTraits(.isHeader)
            Text(verbatim:(here ? "Your phone" : "The other phone") + " has stopped sending" + (now.received >= 1_000_000 ? ", after about \(OlderImport.size(now.received))" : "") +
                 ". Look in \(name). If a call or a locked screen came in between, it may not be finished.")
            if row.answered { OlderMark(.looking) { Text("Telling \(row.place)").shown() } }
            else {
                OlderMain("Yes, finished") { answer(row,true) }
                Second { answer(row,false); again(row) } label: { Words("No, start again") }
                if here && row.door != nil { Second { open(row) } label: { Text(verbatim:"Open \(name)") } }
            }
        case .reading:
            Head(here ? "You can use your phone again" : "You can use the other phone again")
            Text("The older messages are on \(row.place). The newest of each chat now appear here, chat by chat. This goes on by itself.").shown()
            if row.way == .hotspot { Words("Turn the hotspot off. Your computer can go back to its usual Wi-Fi.") }
            OlderMain("OK") { dismiss() }
        case .done: done(row)
        }
    }

    private func answer(_ row: OlderImport, _ finished: Bool) {
        core.call("import_answer",["app_id":row.app,"import_id":row.id,"finished":finished],showResultMessage:false,failure:{ error in
            if error.text("code") != "stale" { core.notice = "Couldn’t send your answer. Try again." }
        }) { _ in }
    }

    @ViewBuilder private func copying(_ row: OlderImport, _ now: OlderImport, _ here: Bool) -> some View {
        Head(here ? "Copying from your phone" : "Copying from the other phone")
        OlderMark(.looking) {
            Text(now.received >= 1_000_000 ? "About \(OlderImport.size(now.received)) so far" : "It has begun").shown().fontWeight(.semibold).monospacedDigit()
        }
        if row.phase == .quiet { Text(verbatim:"Nothing new for a minute. Is \(name) still open on the screen?") }
        if let room = now.room, room < 10_000_000_000 {
            OlderMark(.missing) {
                Text("\(row.Place) is getting full.").shown().fontWeight(.semibold)
                Text(verbatim:"\(OlderImport.size(room)) are left. Make room on it now, or stop the copying in \(name)\(here ? "" : " on the other phone").")
            }
        }
        if here {
            Text(verbatim:"Leave \(name) open on the screen and " + (row.way == .hotspot ? "leave the hotspot on" : "stay on this Wi-Fi") + ". Don’t let the phone lock.")
        } else { Text(verbatim:"Leave \(name) open on the other phone. It has to stay on its Wi-Fi and must not lock.") }
        Words("New messages in this tab wait until it is finished.")
        if here && row.door != nil { OlderMain(name:"Back to \(name)") { open(row) } }
        Text(verbatim:here ? "You can stop it in \(name)." : "You can stop it in \(name) on the other phone. You can use this phone as you like.")
            .font(.footnote).foregroundStyle(.secondary)
    }

    @ViewBuilder private func stopped(_ row: OlderImport, _ here: Bool) -> some View {
        if row.phase == .expired {
            Head("That took too long")
            Text(verbatim:"Nothing was copied. Start again and go to \(name) right away.")
        } else {
            Head("The copying has stopped")
            if let why = why(row,here) { Text(verbatim:why).shown() }
            Text(verbatim:"Everything you see in SZ Chat stays. \(name) may copy some chats a second time.")
        }
        OlderMain("Start again") { again(row) }
        Second { close(row) } label: { Words("Later") }
    }

    private func why(_ row: OlderImport, _ here: Bool) -> String? {
        switch row.reason {
        case .phoneNetwork:
            !here ? "The other phone left the Wi-Fi. Join it again, then start again." :
                row.way == .hotspot ? "The hotspot went off, or \(row.place) left it. Turn it on and join it again, then start again." :
                "This phone left the Wi-Fi. Join it again, then start again."
        case .computerNetwork: "\(row.Place) is on another network now."
        case .computerSlept: "\(row.Place) went to sleep or offline. Wake it up, then start again."
        case .computerVPN: "The VPN on \(row.place) keeps your phone out. Turn it off until the copying is over, then start again."
        case .full: "\(row.Place) is full. New messages wait until there is room. Make room on it, then start again."
        case .person, nil: nil
        }
    }

    @ViewBuilder private func done(_ row: OlderImport) -> some View {
        let one = title(row.chat)
        if row.filled == 0 {
            Head("No older messages came")
            Text(verbatim:"See in \(name) that you chose a chat, then start again.")
            OlderMain("Start again") { again(row) }
            Second { close(row) } label: { Words("Later") }
        } else if row.first {
            Head("It works")
            if one.isEmpty { Words("The newest messages of your first chat are here. Now bring the others, today or any other day.") }
            else { Text(verbatim:"The newest messages in “\(one)” are here. Now bring the others, today or any other day.") }
            if row.goesOn { Words("Older messages keep coming in over the next days.") }
            OlderMain("Bring the others") { core.seenOlder(row.app,row.id); chat = ""; anew(row) }
            Second { close(row) } label: { Words("Later") }
        } else {
            Head("Older messages have arrived")
            if one.isEmpty { Text(row.filled == 1 ? "The newest ones of 1 chat are here." : "The newest ones of \(row.filled) chats are here.").shown() }
            else { Text(verbatim:"The newest messages in “\(one)” are here.") }
            if row.goesOn { Words("Older messages keep coming in over the next days.") }
            OlderMain("Done") { close(row) }
            if one.isEmpty { Second { core.seenOlder(row.app,row.id); chat = ""; anew(row) } label: { Words("A chat is missing") } }
        }
    }
}

/// While it copies from this phone and SZ Chat is in front, this phone sees first that it lost the Wi-Fi.
private struct LeftNetwork: ViewModifier {
    @ObservedObject var phone: PhoneNetwork
    let run: OlderImport?
    let active: Bool
    @EnvironmentObject private var core: Friends
    @State private var joined = false
    private struct Now: Equatable { let run: String; let lost: Bool }

    func body(content: Content) -> some View {
        let copies = run.map { [.running,.quiet].contains($0.phase) && $0.way == .wifi && OlderRuns.isHere($0.id) } ?? false
        content
            .task(id:copies) {
                joined = copies && phone.wifi == true
                if copies { phone.stopLooking(); phone.start(asks:false) }
            }
            .onChange(of:phone.wifi) { _,on in if on == true { joined = true } }
            .task(id:Now(run:copies && active ? run?.id ?? "" : "",lost:phone.wifi == false)) {
                // It has to have been on it before: what can't be told is left to the computer.
                guard copies, active, joined, phone.wifi == false, let run else { return }
                // A change from one access point to the next is no loss.
                try? await Task.sleep(for:.seconds(3))
                guard !Task.isCancelled else { return }
                core.call("import_left",["app_id":run.app,"import_id":run.id],showResultMessage:false,failure:{ _ in }) { _ in }
            }
    }
}

// MARK: Parts

private struct Head: View {
    let text: String
    init(_ text: String) { self.text = text }
    var body: some View { Text(verbatim:text).shown().font(.title2.bold()).accessibilityAddTraits(.isHeader) }
}

/// The one thing to do on a page.
struct OlderMain: View {
    private let text: Text
    private let fixed: Bool
    private let action: () -> Void
    init(_ words: StaticString, action: @escaping () -> Void) { text = Text(verbatim:"\(words)"); fixed = true; self.action = action }
    init(name: String, action: @escaping () -> Void) { text = Text(verbatim:name); fixed = false; self.action = action }
    var body: some View {
        Button(action:action) {
            Group { if fixed { text.shown() } else { text } }.fontWeight(.semibold).frame(maxWidth:.infinity)
        }.buttonStyle(.borderedProminent).controlSize(.large).padding(.top,4)
    }
}

private struct Second<Label: View>: View {
    let action: () -> Void
    @ViewBuilder let label: Label
    var body: some View { Button(action:action) { label.frame(maxWidth:.infinity,minHeight:44).contentShape(Rectangle()) } }
}

struct OlderMark<Content: View>: View {
    let state: OlderCheck.State
    @ViewBuilder let content: Content
    init(_ state: OlderCheck.State, @ViewBuilder content: () -> Content) { self.state = state; self.content = content() }
    var body: some View {
        HStack(alignment:.top,spacing:12) {
            Group {
                switch state {
                case .ok: Image(systemName:"checkmark.circle.fill").shown().foregroundStyle(.green).accessibilityLabel("Fine")
                case .missing: Image(systemName:"exclamationmark.circle.fill").shown().foregroundStyle(.orange).accessibilityLabel("Attention")
                case .looking: ProgressView()
                }
            }.font(.title3).frame(width:26,height:24)
            VStack(alignment:.leading,spacing:3) { content }.frame(maxWidth:.infinity,alignment:.leading)
        }.accessibilityElement(children:.combine)
    }
}

/// The steps in the other app, in its own words, or ours where `own`.
struct OlderSteps: View {
    let lines: [String]
    var own = false
    var body: some View {
        VStack(alignment:.leading,spacing:8) {
            ForEach(lines.indices,id:\.self) { at in
                HStack(alignment:.firstTextBaseline,spacing:8) {
                    Text(verbatim:"\(at + 1).").shown().monospacedDigit()
                    if own { Text(verbatim:lines[at]).shown() } else { Text(verbatim:lines[at]) }
                }.accessibilityElement(children:.combine)
            }
        }
    }
}

private struct OlderHelp: View {
    let lines: [String]
    var body: some View {
        VStack(alignment:.leading,spacing:8) { ForEach(lines.indices,id:\.self) { Text(verbatim:lines[$0]) } }.foregroundStyle(.secondary)
    }
}

private struct OlderCode: View {
    let text: String
    var body: some View {
        if let picture = TabCode.picture(text) {
            Image(uiImage:picture).resizable().interpolation(.none).scaledToFit().frame(maxWidth:240)
                .clipShape(RoundedRectangle(cornerRadius:14)).frame(maxWidth:.infinity).accessibilityLabel("Code for the other phone")
        }
    }
}

private struct OlderCheckRow: View {
    let check: OlderCheck
    let row: OlderImport
    let name: String

    var body: some View {
        if let words {
            OlderMark(check.state) {
                Text(verbatim:words.0).fontWeight(check.state == .missing ? .semibold : .regular)
                if !words.1.isEmpty { Text(verbatim:words.1) }
            }
        }
    }

    /// Nil where there is nothing to say about it.
    private var words: (String,String)? {
        switch check.state {
        case .ok:
            switch check.id {
            case "computer": return ("\(row.Place) is on","")
            case "signed_in": return ("Signed in to \(name) there","")
            case "room": return check.free > 0 ? ("\(OlderImport.size(check.free)) free on \(row.place)","") : nil
            case "wifi": return ("This phone is on Wi-Fi","")
            case "joined": return ("\(row.Place) joined the hotspot","")
            default: return nil
            }
        case .looking:
            switch check.id {
            case "computer": return ("Looking for \(row.place)","")
            case "signed_in": return ("Looking if \(name) is signed in there","")
            case "room": return ("Looking for room on \(row.place)","")
            default: return ("Trying to reach \(row.place) from this phone","")
            }
        case .missing:
            switch check.id {
            case "computer": return ("\(row.Place) can’t be reached","Wake it up and see if it is online.")
            case "chat": return ("No chat chosen yet","Choose the one to begin with.")
            case "signed_in":
                return ("\(name) is signed out on \(row.place)",["Sign in there again first.",row.page,"Not there now? New messages are still in \(name) on your phone."]
                    .filter { !$0.isEmpty }.joined(separator:" "))
            case "room":
                return ("\(row.Place) is nearly full","\(OlderImport.size(check.free)) are free." + (check.needed > 0 ? " Make room for at least \(OlderImport.size(check.needed))." : " Make room on it."))
            case "computer_vpn": return ("The VPN on \(row.place) keeps your phone out","On the computer, turn it off until the copying is over.")
            case "wifi": return ("This phone isn’t on Wi-Fi","Join the Wi-Fi at the place where \(row.place) is.")
            case "may_look": return ("SZ Chat isn’t allowed to look for \(row.place)","Allow “Local Network” for SZ Chat in Settings.")
            case "phone_vpn": return ("The VPN on this phone is in the way","Turn it off until the copying is over.")
            case "other_network":
                return ("Your phone seems to be on another Wi-Fi","Join the one at the place where \(row.place) is. If a VPN is on, turn it off until the copying is over.")
            case "joined": return ("\(row.Place) hasn’t joined the hotspot","On your computer, choose this phone’s hotspot in the Wi-Fi list.")
            default: return ("This phone doesn’t reach \(row.place)","")
            }
        }
    }
}

/// Where the first chat has to be named here.
private struct OlderFirstChat: View {
    let app: String
    @Binding var chat: String
    @EnvironmentObject private var core: Friends
    @State private var choosing = false

    var body: some View {
        let chats = core.linkedRows.filter { LinkedChat.inApp($0.text("conversation_id"),app) }
        let chosen = chats.first { $0.text("conversation_id") == chat }
        Button { choosing = true } label: {
            HStack {
                Words("Which chat first?").foregroundStyle(Color.primary)
                Spacer()
                if let chosen { Text(name:chosen.text("title")).foregroundStyle(.secondary).lineLimit(1) } else { Words("Choose") }
                Image(systemName:"chevron.right").shown().font(.footnote.weight(.semibold)).foregroundStyle(.secondary)
            }.padding(14).background(Color(uiColor:.secondarySystemBackground),in:RoundedRectangle(cornerRadius:12))
        }.buttonStyle(.plain)
        .navigationDestination(isPresented:$choosing) { OlderChatPicker(rows:chats) { chat = $0; choosing = false } }
    }
}

private struct OlderChatPicker: View {
    let rows: [JSON]
    let choose: (String) -> Void
    @State private var query = ""
    var body: some View {
        let shown = rows.filter { PickMatch.matches(query,$0.text("title")) }
        List {
            Section {
                PickSearch(query:$query,count:rows.count,prompt:"Search chats")
                ForEach(shown.indices,id:\.self) { at in
                    let row = shown[at]
                    Button { choose(row.text("conversation_id")) } label: {
                        HStack(spacing:12) { Avatar(row:row); Text(name:row.text("title")).foregroundStyle(Color.primary).lineLimit(2) }
                    }
                }
                if shown.isEmpty { NothingFound() }
            } footer: { Words("A short one is best.") }
        }.screen("Which chat first?").navigationBarTitleDisplayMode(.inline)
    }
}
