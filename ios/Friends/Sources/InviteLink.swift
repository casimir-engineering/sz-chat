import SwiftUI

/// The link that adds whoever opens it as a friend.
struct InviteLink: View {
    @EnvironmentObject private var core: Friends
    @State private var copied = false
    /// The link that is about to be replaced.
    @State private var resetting: String?
    @State private var busy = false

    var body: some View {
        let friend = core.profile.object("links").object("friend")
        let url = friend.text("url")
        if !url.isEmpty {
            Section {
                Text(verbatim:url).font(.callout).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
                Button { MessageClipboard.copy(url); copied = true } label: {
                    Label(copied ? "Copied" : "Copy invite link",systemImage:copied ? "checkmark" : "link").shown()
                }.findable("Copy invite link")
                if let link = URL(string:url) {
                    ShareLink(item:link) { Label("Share invite link",systemImage:"square.and.arrow.up").shown() }.findable("Share invite link")
                }
                if friend.object("reset").text("action") == "reset_friend_link" {
                    Button(words:"Reset link",role:.destructive) { resetting = url }.disabled(busy || !core.ready).findable("Reset link")
                }
            } header: { Words("Invite link") } footer: { Words("Anyone with the link can add you without approval.") }
            .task(id:copied) {
                guard copied, (try? await Task.sleep(for:.seconds(2))) != nil else { return }
                copied = false
            }
            .alert("Reset invite link?",isPresented:Binding(get:{ resetting != nil },set:{ if !$0 { resetting = nil } }),presenting:resetting) { old in
                Button("Reset",role:.destructive) {
                    // It may have been replaced on another device meanwhile.
                    guard core.ready, core.profile.object("links").object("friend").text("url") == old else { return }
                    busy = true
                    core.call("reset_friend_link",[:],showResultMessage:false,failure:{ _ in
                        busy = false
                        core.notice = "Couldn’t update the link."
                    }) { _ in busy = false }
                }
                Button("Cancel",role:.cancel) {}
            } message: { _ in Text("The old link will stop working. Existing friends won’t be affected.") }
        }
    }
}
