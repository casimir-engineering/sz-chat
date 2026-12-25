import SwiftUI

/// The round picture on the page of a person, a group or the own profile. A photo grows to the whole width at a tap
/// and goes back into its place. Letters and signs have nothing more to show.
struct RoundPicture<Small: View>: View {
    /// Empty where there is no photo.
    let path: String
    var name = ""
    let size: CGFloat
    var change: (() -> Void)?
    @ViewBuilder let small: Small
    @State private var place = CGRect.zero
    @State private var large: UIImage?
    @State private var open = false

    private func still(_ change: () -> Void) {
        var plain = Transaction()
        plain.disablesAnimations = true
        withTransaction(plain,change)
    }

    var body: some View {
        Group {
            if path.isEmpty {
                if let change { ChangeablePicture(size:size,change:change) { small } } else { small }
            } else {
                Button {
                    guard let image = ChatPictures.image(path,side:2048) else { return }
                    large = image
                    still { open = true }
                } label: { small.contentShape(Circle()) }
                    .buttonStyle(.plain).accessibilityLabel("Photo").opacity(open ? 0 : 1)
                    .onGeometryChange(for:CGRect.self) { $0.frame(in:.global) } action: { place = $0 }
                    .overlay(alignment:.bottomTrailing) {
                        if let change {
                            Button(action:change) { ChangeSign(size:size).padding(size * 0.06).contentShape(Rectangle()) }
                                .buttonStyle(.plain).accessibilityLabel("Change picture").offset(x:size * 0.06,y:size * 0.06).opacity(open ? 0 : 1)
                        }
                    }
            }
        }
        .coveredFull(isPresented:$open) {
            if let large {
                LargePicture(image:large,path:path,name:name,from:place,change:change) { next in
                    still { open = false }
                    if let next { DispatchQueue.main.async(execute:next) }
                }
            }
        }
    }
}

private struct LargePicture: View {
    let image: UIImage
    let path: String
    let name: String
    let from: CGRect
    let change: (() -> Void)?
    /// With what is to be done once it is closed.
    let closed: ((() -> Void)?) -> Void
    @State private var open = false
    /// In its large place: from here it can be zoomed.
    @State private var there = false
    @State private var pulled: CGFloat = 0
    @State private var saved: Bool?
    @Environment(\.accessibilityReduceMotion) private var reduced
    @Environment(\.scenePhase) private var phase

    private func close(_ next: (() -> Void)? = nil) {
        guard open else { return }
        there = false
        guard !reduced else { closed(next); return }
        withAnimation(.snappy(duration:0.3)) { open = false; pulled = 0 } completion: { closed(next) }
    }

    private func pull(_ way: CGFloat, _ speed: CGFloat?) {
        guard let speed else { pulled = way; return }
        if way > 110 || speed > 900 { close() } else { withAnimation(.snappy(duration:0.25)) { pulled = 0 } }
    }

    var body: some View {
        GeometryReader { space in
            let scale = min(space.size.width / max(1,image.size.width),space.size.height / max(1,image.size.height))
            let whole = CGSize(width:image.size.width * scale,height:image.size.height * scale)
            let size = open ? whole : from.size
            let corner = open ? CGPoint(x:(space.size.width - whole.width) / 2,y:(space.size.height - whole.height) / 2 + pulled) : from.origin
            ZStack(alignment:.topLeading) {
                Color.black.opacity(open ? max(0.35,1 - pulled / 500) : 0)
                if there {
                    ZoomedPhoto(image:image,pull:pull) { close() }.offset(y:pulled)
                } else {
                    Image(uiImage:image).resizable().scaledToFill().frame(width:size.width,height:size.height)
                        .clipShape(RoundedRectangle(cornerRadius:open ? 0 : from.width / 2)).offset(x:corner.x,y:corner.y)
                        .onTapGesture { close() }
                }
            }
        }
        .ignoresSafeArea()
        .overlay(alignment:.top) { if open { top.transition(.opacity) } }
        .overlay(alignment:.bottom) { if open { bottom.transition(.opacity) } }
        .overlay { if phase != .active { Color(uiColor:.systemBackground).ignoresSafeArea() } }
        .screenMark("Photo")
        .accessibilityAction(.escape) { close() }
        .presentationBackground(.clear)
        .onAppear {
            guard !reduced else { open = true; there = true; return }
            withAnimation(.snappy(duration:0.3)) { open = true } completion: { if open { there = true } }
        }
    }

    private var top: some View {
        HStack {
            Button { close() } label: { Image(systemName:"xmark").shown().font(.headline).frame(width:44,height:44).contentShape(Rectangle()) }
                .accessibilityLabel("Close")
            Spacer()
            Text(verbatim:name).font(.headline).lineLimit(1)
            Spacer()
            Color.clear.frame(width:44,height:44)
        }.buttonStyle(.plain).foregroundStyle(.white).padding(.horizontal,8).opacity(pulled > 0 ? 0 : 1)
    }

    private var bottom: some View {
        VStack(spacing:10) {
            if saved == false {
                Words("Couldn’t save. Allow SZ Chat to add photos in iPhone Settings → Privacy & Security → Photos.")
                    .font(.footnote).multilineTextAlignment(.center)
            }
            HStack(spacing:0) {
                control(saved == true ? "Saved to Photos" : "Save",saved == true ? "checkmark" : "square.and.arrow.down") {
                    MessageClipboard.save(picture:path) { saved = $0 }
                }.disabled(saved == true)
                control("Share","square.and.arrow.up") { MessageShare.open(image) }
                if let change { control("Change picture","camera") { close(change) } }
            }
        }.buttonStyle(.plain).foregroundStyle(.white).padding(.horizontal,16).padding(.bottom,8).opacity(pulled > 0 ? 0 : 1)
    }

    private func control(_ title: StaticString, _ sign: String, _ action: @escaping () -> Void) -> some View {
        Button(action:action) {
            VStack(spacing:5) {
                Image(systemName:sign).shown().font(.title3).frame(height:26)
                Words(title).font(.caption)
            }.frame(maxWidth:.infinity,minHeight:54).contentShape(Rectangle())
        }
    }
}

/// The small camera that says a tap changes the picture.
struct ChangeSign: View {
    let size: CGFloat
    var body: some View {
        Image(systemName:"camera.fill").shown().font(.system(size:size * 0.12)).foregroundStyle(.white)
            .frame(width:size * 0.27,height:size * 0.27).background(Color.accentColor,in:Circle())
            .overlay(Circle().stroke(Color(uiColor:.secondarySystemGroupedBackground),lineWidth:2))
    }
}
