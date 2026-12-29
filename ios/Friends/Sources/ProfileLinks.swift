import SwiftUI

struct ProfileLinks: View {
    @EnvironmentObject private var core: Friends
    @State private var pending: String?
    @State private var owner = ""
    @State private var query = ""

    var body: some View {
        let all = core.profile.object("links").rows("downloads")
        let downloads = all.filter { PickMatch.matches(query,$0.text("file_name")) }
        if !all.isEmpty {
            Section(words:"Download links") {
                PickSearch(query:$query,count:all.count)
                if downloads.isEmpty { NothingFound() }
                ForEach(downloads.indices, id: \.self) { i in
                    let link = downloads[i]
                    HStack {
                        VStack(alignment: .leading, spacing: 4) {
                            Text(link.text("file_name")).lineLimit(2)
                            Text([link.text("downloads_label"), link.text("expires_label")]
                                .filter { !$0.isEmpty }.joined(separator: " · "))
                                .font(.footnote).foregroundStyle(.secondary)
                        }
                        Spacer()
                        if link.object("revoke").text("action") == "revoke_link" {
                            Button(words:"Revoke", role: .destructive) {
                                owner = core.profile.object("id").text("friends_id")
                                pending = link.text("link_id").nonempty
                            }.buttonStyle(.borderless)
                        }
                    }.findable("Download links",first:i == 0)
                }
            }
            .alert("Revoke download link?", isPresented: Binding(
                get: { pending != nil }, set: { if !$0 { pending = nil } }
            ), presenting: pending) { id in
                Button("Revoke", role: .destructive) {
                    guard core.ready, !owner.isEmpty,
                          owner == core.profile.object("id").text("friends_id"),
                          core.profile.object("links").rows("downloads").contains(where: { $0.text("link_id") == id }) else { return }
                    core.call("revoke_link", ["link_id": id])
                }
                Button("Cancel", role: .cancel) {}
            } message: { _ in Text("People with this link will no longer be able to download the file.") }
        }
    }
}
