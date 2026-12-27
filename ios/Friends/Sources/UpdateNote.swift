import SwiftUI

/// Says that an update is needed: at the top of the chats, and above the writing field of a chat.
/// If it is the friend who has to update, there is nothing to press here.
struct UpdateNote: View {
    let banner: JSON
    @State private var updating = false
    private var own: Bool { banner.text("kind") == "update_required" }

    var body: some View {
        if (own || banner.text("kind") == "friend_update_required") && !banner.text("text").isEmpty {
            HStack(spacing:12) {
                Label(banner.text("text"),systemImage:"arrow.down.circle")
                    .font(.callout).multilineTextAlignment(.leading).fixedSize(horizontal:false,vertical:true)
                    .frame(maxWidth:.infinity,alignment:.leading)
                if own {
                    Button(words:"Update") {
                        AppUpdates.shared.check(manual:true)
                        updating = true
                    }.buttonStyle(.borderedProminent)
                }
            }
            .padding(.horizontal).padding(.vertical,10).background(.bar)
            .sheet(isPresented:$updating) {
                NavigationStack {
                    AppUpdateSettings()
                        .toolbar { ToolbarItem(placement:.cancellationAction) { Button(words:"Close") { updating = false } } }
                }
            }
        }
    }
}
