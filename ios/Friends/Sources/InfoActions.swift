import SwiftUI

/// The row of buttons under the name on the page of a person, group or chat. The last one mutes, and asks for how long.
struct InfoActions<Buttons: View>: View {
    /// The chat that can be muted here. Nil: no such button.
    let mute: String?
    /// What the list says, until the chat itself is there.
    var before: JSON = [:]
    @ViewBuilder let buttons: Buttons
    @EnvironmentObject private var core: Friends
    @State private var wanted: Bool?
    @State private var failed = false
    @State private var asking = false
    /// Said once after unmuting.
    @State private var told: String?

    /// The chat that is open can be another one.
    private var chat: JSON { before.isEmpty || core.chat.text("conversation_id") == mute ? core.chat : before }

    var body: some View {
        let chat = chat
        let muted = mute != nil && chat.flag("muted")
        VStack(spacing:10) {
            HStack(spacing:8) {
                buttons
                if mute != nil {
                    Button { if muted { change(false) } else { asking = true } } label: {
                        Label(muted ? "Unmute" : "Mute",systemImage:muted ? "bell" : "bell.slash").shown()
                    }.disabled(wanted != nil)
                }
            }.buttonStyle(InfoButton()).padding(.top,6)
            // Below the buttons, so that they stay where they are.
            Group {
                if failed { Words("Couldn’t change this. Try again.").foregroundStyle(.red) }
                else if let line = line(chat,muted) { Text(verbatim:line).shown().foregroundStyle(.secondary) }
            }.font(.footnote).multilineTextAlignment(.center)
        }
        .onChange(of:muted) { _,now in wanted = nil; if now { told = nil } }
        .alert("Mute notifications",isPresented:$asking) {
            MuteTimes.choices(folder:core.alwaysNotifies(despite:chat),follow:{ change(true,follow:true) }) { change(true,until:$0) }
            Button("Cancel",role:.cancel) {}
        }
    }

    /// Until when, by which folder, or that it notifies in spite of that.
    private func line(_ chat: JSON, _ muted: Bool) -> String? {
        guard mute != nil else { return nil }
        if muted {
            if let folder = core.onlyMuted(with:chat) { return FolderMute.with(folder) }
            return MuteTimes.end(chat).map { MuteTimes.muted($0) }
        }
        return told ?? (core.alwaysNotifies(despite:chat) != nil ? "Always notifies" : nil)
    }

    private func change(_ value: Bool, until: Date? = nil, follow: Bool = false) {
        guard let id = mute else { return }
        let words = value ? nil : FolderMute.words([core.mutingFolder(chat)].compactMap { $0 },chats:1)
        wanted = value
        failed = false
        let refused = { wanted = nil; failed = true }
        let done = { if chat.flag("muted") == value { wanted = nil }; told = words }
        if follow { MuteTimes.shared.follow(id,failure:refused,done:done) }
        else if value { MuteTimes.shared.mute(id,until:until,failure:refused,done:done) } else { MuteTimes.shared.unmute(id,failure:refused,done:done) }
    }
}
