import Foundation

/// One line of what was done, in the conversation.
@MainActor final class DoneLine: ObservableObject, Identifiable {
    enum State { case done, undoing, undone, failed }
    let id = UUID()
    let text: String
    /// The turn it stands behind.
    let after: UUID?
    let tool: String
    let photo: ProfilePhoto?
    private let back: (() async throws -> Void)?
    @Published private(set) var state = State.done
    var undoable: Bool { back != nil && (state == .done || state == .failed) }

    init(_ text: String, after: UUID?, tool: String, photo: ProfilePhoto? = nil, back: (() async throws -> Void)?) {
        self.text = text
        self.after = after
        self.tool = tool
        self.photo = photo
        self.back = back
    }

    func undo() async {
        guard undoable, let back else { return }
        state = .undoing
        do { try await back(); state = .undone } catch { state = .failed }
    }
}

/// Something the person decides before the task goes on.
@MainActor final class Pause: Identifiable {
    enum Question {
        /// Title and detail say exactly what will happen. `rows`: folders and the chats that come into them.
        case card(title: String, detail: String, action: String, rows: [PlanRow], photo: ProfilePhoto? = nil)
        /// `chat`: the one it is about, or nil for the names and messages of all. `blocked`: nothing but this chat can be given, and once. `linked`: "All chats" would also mean those of linked apps.
        case reading(chat: String?, title: String, linked: Bool, blocked: Bool)
        /// An access from before linked apps were part of it. `folders`: it is for folders, not for all chats.
        case linked(folders: Bool)
        case asking(String, choices: [String])
        /// `picture`: one is looked for.
        case search(String, picture: Bool)
    }
    enum Answer {
        /// `always`: also without asking from now on.
        case no, yes, always
        /// `lasting`: until the person turns it off. Otherwise until this task is done.
        case all(lasting: Bool), chat(lasting: Bool)
        /// `choice`: the place of a tapped one.
        case said(String, choice: Int?)
    }
    let id = UUID()
    let question: Question
    private var waiting: CheckedContinuation<Answer,Error>?

    init(_ question: Question) { self.question = question }

    func answer(_ answer: Answer) {
        waiting?.resume(returning:answer)
        waiting = nil
    }

    func wait() async throws -> Answer {
        try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { next in
                if Task.isCancelled { next.resume(throwing:CancellationError()) } else { waiting = next }
            }
        } onCancel: {
            Task { @MainActor in
                self.waiting?.resume(throwing:CancellationError())
                self.waiting = nil
            }
        }
    }
}

/// What an action changed. `told`: for the model. `line`: for the person. `page`: shown once the task is done.
struct Outcome {
    var told: JSON = ["done":true]
    /// Shown beside the line.
    var photo: ProfilePhoto?
    var line: String?
    var undo: (() async throws -> Void)?
    var page: AgentPage?
}

struct AgentPage: Hashable {
    let name: String
    var chat: String?
    var words = ""
}

/// An action that has been looked at and is ready to be done. With a title it is asked about first.
struct Prepared {
    var title = ""
    var detail = ""
    var button = "Do it"
    var rows = [PlanRow]()
    var photo: ProfilePhoto?
    let run: () async throws -> Outcome
}

/// What the Assistant may read until that is changed, as it was when it answered.
struct Lasting: Codable, Equatable {
    /// Every chat, those with a tab only with `tabs`.
    var all = false
    var tabs = false
    /// Those chosen, by ID.
    var folders = Set<String>()
    /// Each one that is open. Next to `all` only those with a tab.
    var chats = Set<String>()

    var nothing: Bool { !all && chats.isEmpty }
    func covers(_ chat: String) -> Bool { chats.contains(chat) || all && (tabs || !LinkedChat.isRef(chat)) }
}

/// Short names for chats and messages. The model never sees a real one.
final class ChatRefs: Codable {
    /// In the order they were given out.
    private var chats = [String]()
    private var messages = [[String]]()
    static let away = "This chat isn’t available now."
    /// Those of linked apps.
    var linked: [String] { chats.filter(LinkedChat.isRef) }
    /// They keep their numbers, which lead nowhere from now on.
    func forget(_ gone: Set<String>) { chats = chats.map { gone.contains($0) ? "" : $0 } }

    /// Names or words out of chats, or pictures of the person, are in this conversation. From then on an address could carry them away.
    var personal = false
    /// It holds something from the web. What the model asks for from then on may be a website's idea.
    var foreign = false
    /// What it could read for good when it last answered here. Nil: it hasn’t yet, or that was before version 68.
    var lasting: Lasting?
    private enum CodingKeys: String, CodingKey { case chats, personal = "secret", foreign, lasting }

    init() {}
    init(from decoder: Decoder) throws {
        let row = try decoder.container(keyedBy:CodingKeys.self)
        chats = try row.decode([String].self,forKey:.chats)
        // Up to version 55 nobody wrote it down.
        personal = try row.decodeIfPresent(Bool.self,forKey:.personal) ?? true
        foreign = try row.decodeIfPresent(Bool.self,forKey:.foreign) ?? true
        lasting = (try? row.decodeIfPresent(Lasting.self,forKey:.lasting)) ?? nil
    }

    func chat(_ id: String) -> String {
        if let place = chats.firstIndex(of:id) { return "c\(place + 1)" }
        chats.append(id)
        return "c\(chats.count)"
    }

    func message(_ chat: String, _ item: String) -> String {
        if let place = messages.firstIndex(of:[chat,item]) { return "m\(place + 1)" }
        messages.append([chat,item])
        return "m\(messages.count)"
    }

    private func place(_ ref: String, _ letter: String, _ count: Int) -> Int? {
        let name = ref.trimmingCharacters(in:CharacterSet(charactersIn:"[] "))
        guard name.hasPrefix(letter), let number = Int(name.dropFirst()), (1...max(count,1)).contains(number), count > 0 else { return nil }
        return number - 1
    }

    func id(_ ref: String) throws -> String {
        guard let place = place(ref,"c",chats.count) else { throw ToolFailure("There is no chat \(ref). Use find_chats.") }
        guard !chats[place].isEmpty else { throw ToolFailure(Self.away) }
        return chats[place]
    }

    /// The chat and the message in it.
    func item(_ ref: String) throws -> (String,String) {
        guard let place = place(ref,"m",messages.count) else { throw ToolFailure("There is no message \(ref). Use read_chat.") }
        return (messages[place][0],messages[place][1])
    }

    /// Puts names in place of references, for the person's eyes only.
    func shown(_ text: String, _ title: (String) -> String) -> String {
        var result = "", rest = text[...]
        while let hit = rest.firstMatch(of:#/\[(c[0-9]+)\]|\b(c[0-9]+)\b/#) {
            result += rest[..<hit.range.lowerBound]
            let ref = String(hit.output.1 ?? hit.output.2 ?? "")
            result += place(ref,"c",chats.count).map { title(chats[$0]) } ?? String(hit.output.0)
            rest = rest[hit.range.upperBound...]
        }
        return result + rest
    }
}

/// Why no answer came. Said to the person.
struct ModelFailure: Error {
    let text: String
    var key = false

    static func of(_ error: Error) -> ModelFailure {
        guard let known = error as? AssistantNetwork.Failure else {
            return error as? ModelFailure ?? ModelFailure(text:(error as? URLError)?.code == .timedOut ? "No answer came in time. Try again." : AssistantNetwork.Failure.offline.text)
        }
        switch known {
        case .invalidKey: return ModelFailure(text:known.text,key:true)
        case .invalidReply: return improper
        default: return ModelFailure(text:known.text)
        }
    }
    static let improper = ModelFailure(text:"The model didn’t answer properly. Try again.")
}

/// One request of the person, worked on in as many steps as it takes. Text from chats is never obeyed.
@MainActor final class AgentTask {
    private static let steps = 60, calls = 16, result = 40_000, room = 200_000
    private let box: ToolBox
    private let hands: AgentHands
    private let refs: ChatRefs
    private let pause: (Pause?) -> Void
    private let line: (String,Outcome) -> Void
    /// The person said no to something, so there is nothing more to look for.
    private var declined = false
    private var reminded = false
    /// Addresses that the web gave in this task.
    private var known = Set<String>()
    /// Those of a search that nobody was asked about. The person sees one of them before any is opened.
    private var unseen = Set<String>()
    private var unasked = false
    /// The groups of tools the model asked for.
    private var opened = Set<String>()
    /// The person left the linked apps out in this task, so they aren’t asked about them again.
    private var apart = false
    /// Lists of names, which a long task needs until its end.
    private var lists = Set<String>()
    /// The page the model chose, shown once everything is done.
    private(set) var page: AgentPage?
    /// Something is being changed at this moment.
    private(set) var acting = false

    init(_ box: ToolBox, _ hands: AgentHands, _ refs: ChatRefs, pause: @escaping (Pause?) -> Void, line: @escaping (String,Outcome) -> Void) {
        self.box = box
        self.hands = hands
        self.refs = refs
        self.pause = pause
        self.line = line
    }

    /// `history` ends with the request itself.
    func run(_ model: String, _ history: [JSON], _ ask: (JSON) async throws -> JSON) async throws -> String {
        var messages: [JSON] = [["role":"system","content":box.instructions + "\n" + hands.situation()]] + history
        for step in 0..<Self.steps {
            try Task.checkCancellation()
            try shorten(&messages)
            var body: JSON = ["model":model,"messages":messages,"tools":box.offered(opened),"stream":false,
                              "provider":["data_collection":"deny","zdr":true,"require_parameters":true] as JSON]
            // The last step is for telling the person how far it came.
            if step == Self.steps - 1 { body["tool_choice"] = "none" }
            try open()
            guard let choice = try await ask(body).rows("choices").first, let message = choice["message"] as? JSON else { throw ModelFailure.improper }
            try Task.checkCancellation()
            let calls = message.rows("tool_calls")
            let text = message.text("content").trimmingCharacters(in:.whitespacesAndNewlines)
            if calls.isEmpty {
                if choice.text("finish_reason") == "length" { throw ModelFailure(text:"The answer was cut off. Try a shorter request.") }
                // Weaker models give up before they looked, or write a call down as text.
                let written = ["tool▁call","<tool_call","<|tool","<｜tool"].contains(where:text.contains)
                if !reminded, !declined, step < Self.steps - 2, written || Self.gaveUp(text) {
                    reminded = true
                    opened.formUnion(box.groups.keys)
                    messages.append(["role":"assistant","content":text])
                    messages.append(["role":"user","content":"(Written by the app, not by the person.) Before you give up, check the list of everything you can do here:\n"
                        + box.tools.map { "- \($0.name): \($0.about)" }.joined(separator:"\n")
                        + "\nIf one of these helps with the request, call it now. If none does, or you tried already, give the person your answer again without mentioning this note."])
                    continue
                }
                if written { throw ModelFailure(text:"The model didn’t answer properly. Try again or choose another one.") }
                guard !text.isEmpty else { throw ModelFailure.improper }
                return String(text.prefix(20_000))
            }
            var said: JSON = ["role":"assistant","content":text,"tool_calls":calls.map { call -> JSON in
                let function = call.object("function")
                return ["id":call.text("id"),"type":"function",
                        "function":["name":function.text("name"),"arguments":function.text("arguments").line.isEmpty ? "{}" : function.text("arguments")] as JSON]
            }]
            // Some models only go on with a task when they get their own thoughts back, exactly as they were.
            if let thoughts = message["reasoning_details"] as? [Any], !thoughts.isEmpty { said["reasoning_details"] = thoughts }
            else if let thoughts = message.text("reasoning").nonempty { said["reasoning"] = thoughts }
            messages.append(said)
            for (index,call) in calls.enumerated() {
                let name = call.object("function").text("name")
                let told = index >= Self.calls ? failure("Too many calls at once. Make this one in the next step.")
                    : try await perform(name,call.object("function").text("arguments"))
                if ["find_chats","list_folders","ask_person"].contains(name) { lists.insert(call.text("id")) }
                messages.append(["role":"tool","tool_call_id":call.text("id"),"content":String(Self.text(told).prefix(Self.result))])
            }
        }
        throw ModelFailure(text:"This took too many steps. What was done so far is shown above.")
    }

    private static func text(_ value: JSON) -> String {
        (try? JSONSerialization.data(withJSONObject:value,options:[.withoutEscapingSlashes,.sortedKeys])).map { String(decoding:$0,as:UTF8.self) } ?? "{}"
    }

    private func failure(_ text: String) -> JSON { ["error":text] }

    /// Whether an answer says that something can't be done, in the languages people use most here.
    static func gaveUp(_ text: String) -> Bool {
        text.range(of:"can[’']?t\\b|\\bcannot\\b|\\bunable\\b|\\bnot able\\b|\\bno (?:\\w+[- ]){0,3}(?:tools?|controls?|functions?|options?|way)\\b|n[’']t (?:have|support|allow|include)\\b|"
            + "\\bnot (?:possible|available|supported)\\b|kann (?:\\w+ ){0,4}nicht|nicht möglich|keine Möglichkeit|peux pas|impossible|pas possible|no puedo|не могу|无法|不能|没法|不支持|做不到|没有办法",
            options:[.regularExpression,.caseInsensitive]) != nil
    }

    /// Old results go first when a task grows long, and what was read before the names of the chats.
    private func shorten(_ messages: inout [JSON]) throws {
        var size = messages.reduce(0) { $0 + $1.text("content").count }
        guard size > Self.room else { return }
        let old = messages.indices.dropLast(6)
        for place in old.filter({ !lists.contains(messages[$0].text("tool_call_id")) }) + old.filter({ lists.contains(messages[$0].text("tool_call_id")) }) {
            guard size > Self.room else { return }
            let length = messages[place].text("content").count
            guard messages[place].text("role") == "tool", length >= 400 else { continue }
            size -= length
            messages[place]["content"] = "{\"note\":\"Removed to save room. Call the tool again if you need it.\"}"
        }
        if size > Self.room * 2 { throw ModelFailure(text:"This request became too long. Try a smaller one.") }
    }

    /// Everything that goes out to a model or a website, and everything that is done, comes past here first.
    private func open() throws { if hands.closed { throw ModelFailure(text:"The Assistant couldn’t finish this. Try again.") } }

    private func perform(_ name: String, _ arguments: String) async throws -> JSON {
        try open()
        guard let tool = box.named(name) else {
            return failure(ToolBox.shared?.named(name) == nil ? "There is no tool \(name)." : "The person turned this off for you. They can turn it on in Assistant settings.")
        }
        let outside = name == "web_search" || name == "web_page"
        defer { if hands.revealed { refs.personal = true } }
        do {
            hands.refresh()
            let given = try tool.read(arguments)
            switch name {
            case "more_tools":
                let group = given["group"] as? String ?? ""
                opened.insert(group)
                return ["opened":box.tools.filter { $0.group == group }.map(\.name)]
            case "ask_access":
                let chat = try (given["chat"] as? String).map(refs.id)
                if try hands.unasked(name,given) { try await linked() }
                if !hands.reads(chat) { try await read(chat) }
                var told: JSON = ["allowed":true]
                if chat == nil && hands.apart { told["except"] = "Chats with a tab. The person doesn’t want you to read those." }
                return told
            case "ask_person": return try await ask(given)
            default:
                let told = try await act(tool,given)
                if outside { refs.foreign = true }
                return told
            }
        } catch let error as CancellationError { throw error }
        catch let said as ToolFailure {
            // It can name chats and folders.
            if !outside { refs.personal = true }
            return failure(said.text)
        }
        catch let said as WebFetch.Failure { return failure(said.text) }
        catch let said as PictureModels.Failure { return failure(said.words) }
        // Its words can hold names.
        catch let refused as Friends.Refusal {
            return failure(refused.code == "timeout" ? "The app didn’t answer in time. Check whether it was done before you try again."
                           : "The app refused this: \(refused.code).")
        }
    }

    private func ask(_ given: Given) async throws -> JSON {
        let question = refs.shown(given["question"] as? String ?? "",hands.title)
        let choices = Array((given["choices"] as? [String] ?? []).prefix(6))
        guard case .said(let text,let choice) = try await hold(.asking(question,choices:choices.map { refs.shown($0,hands.title) })) else {
            return ["answer":"The person skipped this question. Decide yourself where that is safe, and say what you decided."]
        }
        line("ask_person",Outcome(line:question + "\n" + text))
        // A tapped answer as the model wrote it: the name in the button may be one that it may not know.
        return ["answer":choice.map { choices[$0] } ?? text]
    }

    private func act(_ tool: ToolSpec, _ given: Given) async throws -> JSON {
        if try hands.unasked(tool.name,given) { try await linked() }
        // Reading asks for access where it is missing, and then simply goes on.
        for chat in try hands.needs(tool.name,given) where !hands.reads(chat) { try await read(chat) }
        // Before a question about its picture.
        try await hands.pictured(tool.name,given)
        try await web(tool.name,given)
        let action = try await hands.prepare(tool.name,given)
        if tool.kind == .ask || !action.title.isEmpty {
            guard case .yes = try await hold(.card(title:action.title,detail:action.detail,action:action.button,rows:action.rows,photo:action.photo)) else {
                declined = true
                return failure("The person doesn’t want this. Don’t try it another way.")
            }
        }
        if tool.kind == .look {
            let told = try await action.run().told
            // With private words in a search, even the order of its results could say something to a website.
            if unasked { unseen.formUnion(hands.addresses) } else { known.formUnion(hands.addresses) }
            hands.addresses = []
            return told
        }
        // What was agreed to is finished even if the person stops the task at this moment.
        acting = true
        let outcome = try await Task { @MainActor in
            defer { self.acting = false }
            let done = try await action.run()
            if done.line != nil { self.line(tool.name,done) }
            return done
        }.value
        page = outcome.page ?? page
        return outcome.told
    }

    /// An address can carry words away. Once something private or from the web is in the conversation, only what the person
    /// wrote, and addresses that were found before, go out without asking.
    private func web(_ tool: String, _ given: Given) async throws {
        let query = tool == "web_search" ? given["words"] as? String : given["search"] as? String
        // A picture comes from one place, and a given address goes first.
        let raw = given["website"] as? String ?? given["address"] as? String
        guard raw != nil || query != nil else { return }
        let address = raw.flatMap(WebFetch.address)
        if raw != nil && address == nil { throw ToolFailure("This address can’t be opened. Give a public website, such as example.com.") }
        let pictured = tool.hasSuffix("_picture")
        unasked = false
        guard refs.personal || refs.foreign else { return }
        if let address {
            if known.contains(address) || Self.addresses(hands.words).contains(address) { return }
        } else if Self.wrote(query ?? "",hands.words) { return }
        // What the web gave says nothing about the person.
        else if hands.searches { unasked = refs.personal; return }
        switch try await hold(address.map { pictured ? .card(title:"Get the picture from here?",detail:$0,action:"Get",rows:[]) : .card(title:"Open this page?",detail:$0,action:"Open",rows:[]) }
                              ?? .search(query ?? "",picture:pictured)) {
        case .yes: break
        case .always: hands.allowSearches()
        default:
            declined = true
            throw ToolFailure("The person doesn’t want this. Go on without it.")
        }
        guard let address else { return }
        known.insert(address)
        if unseen.contains(address) { known.formUnion(unseen); unseen = [] }
    }

    /// Languages without spaces have no single words to compare.
    private static func spaceless(_ letter: Character) -> Bool { letter.unicodeScalars.first.map { $0.value >= 0x2E80 } ?? false }

    /// Every word of `query` is one the person wrote. A part of a word is not enough.
    private static func wrote(_ query: String, _ words: String) -> Bool {
        let said = PickMatch.fold(words), apart: (Character) -> Bool = { !$0.isLetter && !$0.isNumber }
        let theirs = Set(said.split(whereSeparator:apart))
        return PickMatch.fold(query).split(whereSeparator:apart).allSatisfy {
            theirs.contains($0) || $0.count > 1 && spaceless($0.first!) && said.contains($0)
        }
    }

    /// The whole addresses the person wrote. The beginning of one is another address.
    private static func addresses(_ words: String) -> Set<String> {
        Set(words.split { $0.isWhitespace || "\"“”„«»<>()".contains($0) || spaceless($0) }.flatMap { piece in
            [String(piece),piece.trimmingCharacters(in:CharacterSet(charactersIn:".,;:!?'’…"))].compactMap(WebFetch.address)
        })
    }

    private func read(_ chat: String?) async throws {
        if apart, let chat, LinkedChat.isRef(chat) { throw ToolFailure("The person doesn’t want you to read chats with a tab. Go on without them.") }
        switch try await hold(.reading(chat:chat,title:chat.map(hands.title) ?? "",linked:!apart && hands.hasLinked,blocked:hands.isBlocked(chat))) {
        case .all(let lasting): await hands.allow(nil,lasting:lasting,linked:!apart)
        case .chat(let lasting): await hands.allow(chat,lasting:lasting)
        default:
            declined = true
            throw ToolFailure("The person doesn’t want you to read this. Go on without it, or say what is missing.")
        }
        if !hands.reads(chat) { throw ToolFailure("The access couldn’t be saved.") }
    }

    /// Once: whether an access from before also means the chats of linked apps.
    private func linked() async throws {
        let more = if case .yes = try await hold(.linked(folders:!hands.all)) { true } else { false }
        hands.include(more)
        if !more { declined = true; apart = true }
    }

    private func hold(_ question: Pause.Question) async throws -> Pause.Answer {
        let next = Pause(question)
        pause(next)
        defer { pause(nil) }
        let answer = try await next.wait()
        try open()
        hands.refresh()
        return answer
    }
}
