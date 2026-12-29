import SwiftUI

/// Where a photo or video will be, while it waits to be downloaded or is on its way. A video that is here keeps this look.
struct PicturePlace: View {
    enum Sign: Equatable {
        case none, play, get
        /// On its way. How far is known only sometimes.
        case coming(Double?)
    }
    let picture: UIImage?
    let icon: String
    let size: CGSize
    let sign: Sign
    /// How large the file is, or how long the video.
    let note: String
    var film = false

    var body: some View {
        ZStack {
            if let picture { Image(uiImage:picture).resizable().scaledToFill() }
            else {
                Color.secondary.opacity(0.14)
                if sign == .none { Image(systemName:icon).shown().font(.title2).foregroundStyle(.secondary) }
            }
            switch sign {
            case .none: EmptyView()
            case .play: round { Image(systemName:"play.fill").shown().font(.title2) }
            case .get: round { Image(systemName:"arrow.down").shown().font(.title2.weight(.semibold)) }
            case .coming(let part):
                round {
                    if let part {
                        Circle().trim(from:0,to:min(max(part,0.03),1)).stroke(style:StrokeStyle(lineWidth:3,lineCap:.round))
                            .rotationEffect(.degrees(-90)).padding(5).animation(.linear(duration:0.2),value:part)
                    } else { ProgressView().tint(.white) }
                }
            }
        }
        .frame(width:size.width,height:size.height)
        .overlay(alignment:.topLeading) {
            if !note.isEmpty {
                HStack(spacing:4) {
                    if film { Image(systemName:"video.fill").shown() }
                    Text(verbatim:note).shown()
                }.font(.caption2).foregroundStyle(.white).padding(.horizontal,7).padding(.vertical,3)
                    .background(.black.opacity(0.45),in:Capsule()).padding(6)
            }
        }
        .clipShape(RoundedRectangle(cornerRadius:11)).contentShape(RoundedRectangle(cornerRadius:11))
    }

    private func round<Content: View>(@ViewBuilder _ content: () -> Content) -> some View {
        content().foregroundStyle(.white).frame(width:48,height:48).background(.black.opacity(0.45),in:Circle())
    }
}

/// Which photos, voice messages and videos of friends come without a tap. The words come with the choices.
struct ArrivingFiles: View {
    @EnvironmentObject private var core: Friends
    /// What was just chosen, until it is saved.
    @State private var wanted: [String:Int] = [:]
    private var all: JSON { core.settings.object("auto_files") }

    var body: some View {
        Form {
            Section {
                choice("mobile")
                choice("wifi")
            } footer: { Text(verbatim:all.text("note")) }
        }
        .disabled(!core.ready)
        .leadsToRow()
        .navigationTitle(Text(verbatim:all.text("label"))).navigationBarTitleDisplayMode(.inline)
    }

    private func choice(_ network: String) -> some View {
        let now = all.object(network)
        let choices = now.rows("choices")
        return Picker(selection:Binding(get:{ wanted[network] ?? now["mb"] as? Int ?? 0 },set:{ choose(network,$0) })) {
            ForEach(choices.indices,id:\.self) { index in
                Text(verbatim:choices[index].text("label")).tag(choices[index]["mb"] as? Int ?? 0)
            }
        } label: { Text(verbatim:now.text("label")) }.findable(now.text("label"))
    }

    private func choose(_ network: String, _ size: Int) {
        wanted[network] = size
        core.call("set_auto_files",[network + "_mb":size],showResultMessage:false,failure:{ _ in
            wanted[network] = nil
            core.notice = "Couldn’t save this. Try again."
        }) { _ in
            core.settings["auto_files"] = saved(network,size)
            wanted[network] = nil
        }
    }

    private func saved(_ network: String, _ size: Int) -> JSON {
        var next = all, one = all.object(network)
        one["mb"] = size
        next[network] = one
        return next
    }
}
