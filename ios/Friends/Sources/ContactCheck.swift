import Combine
import SwiftUI

/// What a friend’s scanned code turned out to be. The title and the text come from the library.
struct ContactCheck: Equatable {
    let result: String
    let title: String
    var text = ""
    var chat = ""
    var friendsID = ""

    static let failed = ContactCheck(result:"",title:"This code couldn’t be checked",text:"Try again.")

    /// [raw] is what stands in the code besides its text. A photo of a code proves nothing, so it goes without.
    /// [chat]: scanned on that friend’s page, so only their code counts.
    static func ask(_ text: String, raw: Data?, camera: Bool, chat: String = "", core: Friends, done: @escaping (ContactCheck?) -> Void) {
        var fields: JSON = ["text":text,"camera":camera]
        if camera, let raw { fields["raw"] = raw.base64EncodedString() }
        if !chat.isEmpty { fields["conversation_id"] = chat }
        core.call("scan_contact",fields,showResultMessage:false,failure:{ _ in done(nil) }) { reply in
            done(ContactCheck(result:reply.text("result"),title:reply.text("title"),text:reply.text("text"),
                              chat:reply.text("conversation_id"),friendsID:reply.text("friends_id")))
        }
    }

    var sign: (name: String, color: Color) {
        switch result {
        case "checked": ("checkmark.seal.fill",.green)
        case "wrong": ("exclamationmark.triangle.fill",.red)
        case "own": ("person.crop.circle",.secondary)
        default: ("qrcode",.secondary)
        }
    }
}

struct ContactCheckPage<Actions: View>: View {
    let check: ContactCheck
    @ViewBuilder let actions: Actions
    /// Their device confirms a scan a moment later.
    @StateObject private var details = LiveView()

    var body: some View {
        let text = details.data.object("verification").text("body").nonempty ?? check.text
        ContentUnavailableView {
            Label { Text(verbatim:check.title) } icon: { Image(systemName:check.sign.name).shown().foregroundStyle(check.sign.color) }
        } description: {
            if !text.isEmpty { Text(verbatim:text) }
        } actions: { actions }
        .follows(details,"details",["conversation_id":check.chat],when:check.result == "checked")
    }
}

/// A view of the library for as long as its page is on screen. Some also tell the library that the person is there.
@MainActor final class LiveView: ObservableObject {
    @Published private(set) var data: JSON = [:]
    @Published private(set) var failed = false
    private var session: UUID?
    private var subscription = ""
    /// A snapshot can come before the answer that names its subscription.
    private var early: [String: JSON] = [:]
    private var listener: AnyCancellable?

    func open(_ view: String, _ params: JSON, core: Friends) {
        guard core.ready, session == nil else { return }
        let owner = UUID()
        session = owner
        failed = false
        listener = NotificationCenter.default.publisher(for:.conversationDetailsSnapshot,object:core).sink { [weak self] notice in
            guard let self, let frame = notice.userInfo as? JSON, let key = frame.text("subscription").nonempty else { return }
            if key == subscription { data = frame.object("data") }
            else if subscription.isEmpty { early[key] = frame.object("data") }
        }
        core.call("subscribe",["view":view,"params":params],showResultMessage:false,failure:{ [weak self] _ in
            guard let self, session == owner else { return }
            end()
            failed = true
        }) { [weak self] reply in
            let key = reply.text("subscription")
            guard let self, session == owner else {
                if core.ready, !key.isEmpty { core.call("unsubscribe",["subscription":key],showResultMessage:false,failure:{ _ in },done:nil) }
                return
            }
            subscription = key
            if let first = early[key] { data = first }
            early.removeAll()
        }
    }

    func close(_ core: Friends) {
        if core.ready, !subscription.isEmpty {
            core.call("unsubscribe",["subscription":subscription],showResultMessage:false,failure:{ _ in },done:nil)
        }
        end()
    }

    private func end() {
        session = nil
        listener = nil
        subscription = ""
        early.removeAll()
        data = [:]
    }
}

private struct FollowsView: ViewModifier {
    let live: LiveView
    let view: String
    let params: JSON
    let wanted: Bool
    /// The page is open for as long as it wasn’t left: also behind another main page, the app lock or another app.
    let steady: Bool
    @EnvironmentObject private var core: Friends
    @ObservedObject private var lock = AppLock.shared
    @Environment(\.scenePhase) private var phase
    @Environment(\.mainPageShown) private var shown
    @State private var here = false

    /// A question of iOS or the notifications over the app don’t end it.
    private var on: Bool { wanted && core.ready && (steady || shown && phase != .background && !lock.locked) }

    func body(content: Content) -> some View {
        content
            .onAppear { here = true; if on { live.open(view,params,core:core) } }
            .onDisappear { here = false; live.close(core) }
            .onChange(of:on) { _,on in if on && here { live.open(view,params,core:core) } else { live.close(core) } }
    }
}

private struct MainPageShown: EnvironmentKey { static let defaultValue = true }

extension EnvironmentValues {
    /// False on a main page that lies behind another one. What is open on it stays there.
    var mainPageShown: Bool {
        get { self[MainPageShown.self] }
        set { self[MainPageShown.self] = newValue }
    }
}

extension View {
    func follows(_ live: LiveView, _ view: String, _ params: JSON = [:], when wanted: Bool = true, steady: Bool = false) -> some View {
        modifier(FollowsView(live:live,view:view,params:params,wanted:wanted,steady:steady))
    }

    /// Whether a friend scanned this person’s code just now. [here] is false while something of the page itself lies over it.
    func asksAboutScan(_ question: JSON, here: Bool) -> some View { modifier(AsksAboutScan(question:question,here:here)) }
}

private struct AsksAboutScan: ViewModifier {
    let question: JSON
    let here: Bool
    @EnvironmentObject private var core: Friends
    @Environment(\.mainPageShown) private var shown
    @State private var asked: JSON?

    private var wanted: String { here && shown && !core.scanning ? question.text("conversation_id") : "" }

    func body(content: Content) -> some View {
        content
            .task(id:wanted) {
                asked = nil
                guard !wanted.isEmpty else { return }
                // A dialog can’t open while the scanner is still closing.
                await ScreenCover.settled()
                if !Task.isCancelled { asked = question }
            }
            .alert(Text(verbatim:asked?.text("title") ?? ""),isPresented:Binding(get:{ asked != nil },set:{ if !$0 { asked = nil } }),presenting:asked) { question in
                let answers = question.rows("actions").filter { $0.text("action") == "scan_answer" }
                ForEach(answers.indices,id:\.self) { index in
                    let yes = answers[index].flag("yes")
                    Button(role:yes ? nil : .cancel) { answer(question,yes) } label: { Text(verbatim:answers[index].text("label")) }
                }
            } message: { Text(verbatim:$0.text("text")) }
    }

    private func answer(_ question: JSON, _ yes: Bool) {
        core.call("scan_answer",["conversation_id":question.text("conversation_id"),"yes":yes],showResultMessage:false,failure:{ error in
            guard yes else { return }
            core.notice = error.text("message").nonempty ?? "This couldn’t be saved. Ask your friend to scan your code again."
        },done:nil)
    }
}
