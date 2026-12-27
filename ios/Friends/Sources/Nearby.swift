import SwiftUI

struct AddFriend: View {
    @EnvironmentObject var core: Friends
    @Environment(\.accessibilityReduceMotion) private var reduced
    @State private var id: String
    @State private var directory = NearbyDirectory()
    @State private var busy = Set<String>()
    @State private var chat: String?
    @State private var account = ""
    @State private var requestStatus = ""
    /// The sent requests and the friends when the list last changed. Once a request is answered, “sent” is out of date.
    @State private var waiting = Set<String>()
    @State private var friends = Set<String>()
    @State private var query = ""

    init(id: String = "") { _id = State(initialValue: id) }

    private func send(_ intent: String, _ fields: JSON, key: String) {
        let owner = core.list.object("footer").text("friends_id")
        guard core.ready, !owner.isEmpty, busy.insert(key).inserted else { return }
        if intent == "add_by_id" { requestStatus = "" }
        core.call(intent, fields, showResultMessage: intent != "add_by_id", failure: { error in
            guard owner == core.list.object("footer").text("friends_id") else { return }
            busy.remove(key)
            let message = error.text("message").nonempty ?? "Try again."
            if intent == "add_by_id" { requestStatus = message }
            else { core.notice = message }
        }, done: { result in
            guard owner == core.list.object("footer").text("friends_id") else { return }
            busy.remove(key)
            if intent == "add_by_id" {
                id = ""
                requestStatus = result.text("message").nonempty ?? "Friend request sent."
            }
        })
    }

    private func sendID() {
        let value = FriendsID.typed(id)
        guard !value.isEmpty, value.utf8.count <= 128 else { return }
        if value == FriendsID.typed(core.profile.object("id").text("friends_id")) {
            requestStatus = "That’s your Friends ID."
            return
        }
        send("add_by_id", ["friends_id": value], key: "id")
    }

    private func respond(_ intent: String, to entry: NearbyEntry) {
        // A touch may span a new snapshot. Send only an action still offered for that same person.
        let rows = directory.pending + directory.people(core.nearby.rows("people"))
        guard let current = rows.first(where: { $0.id == entry.id }), current.allows(intent),
              current.row.flag("unconfirmed_answer") == entry.row.flag("unconfirmed_answer") else { return }
        let fields = intent == "send_request" ? ["nearby_id":entry.nearby] : ["conversation_id":entry.conversation]
        send(intent, fields, key:entry.id)
    }

    var body: some View {
        let data = core.nearby
        let people = directory.people(data.rows("people"))
        let filter = query.trimmingCharacters(in: .whitespacesAndNewlines)
        let requests = visible(directory.pending, matching: filter)
        let accepted = visible(directory.accepted, matching: filter)
        let discovered = visible(people, matching: filter)
        let trimmed = FriendsID.typed(id)
        Form {
            Section(words:"Friends ID") {
                HStack {
                    TextField("Friends ID", text:$id).autocorrectionDisabled().textInputAutocapitalization(.never)
                        .submitLabel(.send).onSubmit { sendID() }
                        .disabled(busy.contains("id"))
                    Button(words:"Send request", action: sendID)
                        .buttonStyle(.borderless).disabled(trimmed.isEmpty || trimmed.utf8.count > 128 || busy.contains("id"))
                }
                FriendsIDScanControls(id: $id) { chat = $0 }.disabled(busy.contains("id"))
                if !requestStatus.isEmpty { Text(requestStatus).font(.footnote).foregroundStyle(.secondary) }
            }
            Section(words:"Nearby") {
                let visibility = data.object("visibility")
                let action = visibility.object("action").text("action")
                let visible = action == "stop_visibility"
                if visible || action == "start_visibility" {
                    HStack {
                        if visible {
                            Label(visibility.text("remaining_label"),systemImage:"dot.radiowaves.left.and.right")
                                .monospacedDigit().accessibilityLabel(visibility.text("remaining_accessibility_label"))
                            Spacer()
                        }
                        Button(visible ? "Stop" : "Show me for 5 minutes") {
                            guard NearbyEntry.offers(core.nearby.object("visibility").object("action"), intent: action) else { return }
                            send(action, [:], key:"visibility")
                        }
                            .buttonStyle(.borderless).disabled(busy.contains("visibility"))
                    }
                    Words("People nearby can see your name and picture while you’re visible.").font(.footnote).foregroundStyle(.secondary)
                }
                ForEach(["alert", "note"], id:\.self) { key in
                    let notice = data.object(key)
                    if !notice.isEmpty {
                        VStack(alignment:.leading,spacing:4) {
                            if !notice.text("title").isEmpty { Text(notice.text("title")).bold() }
                            let body = notice.text("body") + notice.text("text")
                            if !body.isEmpty { Text(body).font(.footnote).foregroundStyle(.secondary) }
                            if NearbyEntry.offers(notice.object("action"), intent: "activate") {
                                Button(notice.object("action").text("label")) {
                                    guard NearbyEntry.offers(core.nearby.object(key).object("action"), intent: "activate") else { return }
                                    send("activate", [:], key:"activate")
                                }
                            }
                        }
                    }
                }
            }
            PickSearch(query:$query,count:people.count + directory.pending.count + directory.accepted.count,prompt:"Search people")
            if !requests.isEmpty { Section(words:"Requests") { entries(requests) } }
            if !accepted.isEmpty { Section(words:"New friends") { entries(accepted) } }
            if !discovered.isEmpty {
                Section(words:"People nearby") { entries(discovered) }
            } else if !filter.isEmpty && requests.isEmpty && accepted.isEmpty {
                NothingFound()
            } else if directory.pending.isEmpty && directory.accepted.isEmpty && !data.object("empty").text("title").isEmpty {
                Text(data.object("empty").text("title")).foregroundStyle(.secondary)
            }
        }
        .screen("Add a friend").navigationBarTitleDisplayMode(.inline)
        .scanButton()
        .navigationDestination(item:$chat) { Chat(id:$0) }
        .animation(reduced ? nil : .smooth(duration:0.24), value:(directory.pending + directory.accepted + people).map { $0.id + $0.kind.rawValue })
        .disabled(!core.ready)
        .onReceive(core.$list) { snapshot in
            let owner = snapshot.object("footer").text("friends_id")
            if account != owner {
                // A scanned ID is already in the field when this screen opens.
                if !account.isEmpty { id = "" }
                account = owner
                directory = NearbyDirectory()
                busy.removeAll()
                query = ""
                requestStatus = ""
            }
            let apps = core.carrierIDs
            // Whom the person asked in a linked app is on that app’s page of the contacts.
            directory.update(snapshot.rows("rows").filter {
                !apps.contains($0.text("conversation_id")) && ($0.text("request_direction") != "outgoing" || $0.object("app").isEmpty)
            })
            let sent = Set(directory.pending.filter { $0.kind == .outgoing }.map(\.conversation))
            let known = Set(snapshot.rows("rows").filter(LinkedChat.quiets).map { $0.text("conversation_id") })
            if !waiting.isSubset(of:sent) || !known.isSubset(of:friends) { requestStatus = "" }
            waiting = sent
            friends = known
        }
        .task(id:core.ready) {
            guard core.ready else { busy.removeAll(); return }
            // Each mounted task owns its subscription until SwiftUI cancels that same task.
            let owner = UUID()
            core.watchNearby(true, owner:owner)
            defer { core.watchNearby(false, owner:owner) }
            let lifetime = AsyncStream<Void> { _ in }
            for await _ in lifetime {}
        }
    }

    private func visible(_ entries: [NearbyEntry], matching query: String) -> [NearbyEntry] {
        guard !query.isEmpty else { return entries }
        return entries.filter { PickMatch.matches(query,$0.row.text("title")) }
    }

    private func entries(_ entries: [NearbyEntry]) -> some View {
        ForEach(entries) { entry in
            let name = entry.row.text("title")
            let request = entry.kind == .incoming
            let warning = request && entry.row.flag("unconfirmed_answer")
            let detail = entry.kind == .outgoing ? "Pending" : request ? entry.row.text("subtitle") :
                entry.kind == .friend ? entry.row.text("status_label") : entry.row.object("found").text("label")
            VStack(alignment:.leading,spacing:8) {
                HStack(spacing:12) {
                    Avatar(row:entry.row)
                    VStack(alignment:.leading, spacing:3) {
                        Text(name).font(.headline).lineLimit(2)
                        if !detail.isEmpty { Text(detail).font(.subheadline).foregroundStyle(.secondary) }
                    }
                    Spacer(minLength:2)
                    if busy.contains(entry.id) { ProgressView() }
                    else if entry.canRequest {
                        Button(words:"Invite") { respond("send_request",to:entry) }
                            .buttonStyle(.borderedProminent).accessibilityLabel("Invite \(name)")
                    } else if entry.kind == .outgoing {
                        Button(words:"Cancel") { respond("cancel_request",to:entry) }
                            .buttonStyle(.bordered).accessibilityLabel("Cancel request to \(name)")
                    } else if entry.kind == .friend {
                        Button(words:"Chat") { chat = entry.conversation }
                            .buttonStyle(.bordered).accessibilityLabel("Chat with \(name)")
                    }
                }
                if request {
                    if warning {
                        Words("Compare the verification code with your friend before accepting.").font(.footnote).foregroundStyle(.secondary)
                    }
                    HStack {
                        if warning {
                            Button(words:"Review request") { chat = entry.conversation }
                                .buttonStyle(.borderedProminent).accessibilityLabel("Review request from \(name)")
                        } else if entry.allows("accept_request") {
                            Button(words:"Accept") { respond("accept_request",to:entry) }
                                .buttonStyle(.borderedProminent).accessibilityLabel("Accept \(name)’s request")
                        }
                        if entry.allows("decline_request") {
                            Button(words:"Decline") { respond("decline_request",to:entry) }
                                .buttonStyle(.bordered).accessibilityLabel("Decline \(name)’s request")
                        }
                        if !warning {
                            Button(words:"Details") { chat = entry.conversation }
                                .buttonStyle(.borderless).accessibilityLabel("View request from \(name)")
                        }
                    }
                }
            }
            .buttonBorderShape(.capsule).disabled(busy.contains(entry.id))
            .transition(.opacity.combined(with:.move(edge:.top)))
        }
    }
}
