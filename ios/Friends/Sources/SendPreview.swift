import SwiftUI

/// Which photo the preview begins with, and how many of the chosen ones couldn’t be opened.
struct PreviewStart: Identifiable {
    let id = UUID()
    let first: String?
    var missing = 0
}

/// The photos and videos of the draft, large, with the words that go with them. Back keeps them in the draft.
struct SendPreview: View {
    let start: PreviewStart
    @Binding var pictures: [PastedPicture]
    @Binding var words: String
    let title: String
    let ready: Bool
    /// Whether whoever gets the words sees bold ones as such. In other apps they would read the signs.
    let styles: Bool
    /// Whether photos go out as they are. Nil where they always do.
    let original: Binding<Bool>?
    let send: () -> Void
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var phase
    @EnvironmentObject private var core: Friends
    @ObservedObject private var phone = DirectCalls.shared
    @StateObject private var film = FilmPlayer()
    @State private var current: String
    @State private var editing: Editing?
    @State private var busy = false
    @State private var failed = false
    @FocusState private var writing: Bool

    /// `file`: the photo it is made from, which isn’t what the draft has once it was changed before.
    private struct Editing { let id: String; let file: PendingMedia; let before: PhotoEdit; let drawing: Bool; let photo: EditedPhoto }

    init(start: PreviewStart, pictures: Binding<[PastedPicture]>, words: Binding<String>, title: String, ready: Bool, styles: Bool = false, original: Binding<Bool>? = nil, send: @escaping () -> Void) {
        self.original = original
        self.styles = styles
        self.start = start
        _pictures = pictures
        _words = words
        self.title = title
        self.ready = ready
        self.send = send
        _current = State(initialValue:start.first ?? pictures.wrappedValue.first?.id ?? "")
    }

    private var place: Int { pictures.firstIndex { $0.id == current } ?? 0 }
    private var picture: PastedPicture? { pictures.indices.contains(place) ? pictures[place] : nil }

    var body: some View {
        Group {
            if let editing {
                PhotoEditor(photo:editing.photo,before:editing.before,drawing:editing.drawing) { self.editing = nil } use: { finish(editing,$0) }
            } else { preview }
        }
        .environment(\.colorScheme,.dark)
        .overlay { if phase != .active { Color(uiColor:.systemBackground).ignoresSafeArea() } }
        .screenMark("Preview")
        .onChange(of:core.ready) { _,ready in if !ready { dismiss() } }
        .onChange(of:pictures.isEmpty,initial:true) { _,empty in if empty { dismiss() } }
        .onChange(of:phase) { _,now in if now == .background { film.pause() } }
        .onChange(of:phone.current.state) { _,now in if now != .idle { film.pause() } }
        .task(id:picture?.url) {
            film.close()
            if let picture, picture.video { await film.open(picture.url,play:false) }
        }
        .onDisappear { film.close() }
    }

    private var preview: some View {
        TabView(selection:$current) {
            ForEach(pictures) { picture in
                Group {
                    if picture.video { FilmPage(file:picture.url,film:picture.id == current ? film : nil) { writing = false } }
                    else { StillPage(file:picture.url) { writing = false } }
                }.tag(picture.id)
            }
        }
        .tabViewStyle(.page(indexDisplayMode:.never))
        .overlay { if picture?.video == true, film.player != nil { FilmButton(film:film) } }
        .overlay { if busy { ProgressView().controlSize(.large).tint(.white) } }
        .safeAreaInset(edge:.top,spacing:0) { top }
        .safeAreaInset(edge:.bottom,spacing:0) { bottom }
        .background(Color.black.ignoresSafeArea())
    }

    private var top: some View {
        HStack(spacing:0) {
            sign("chevron.left","Back") { dismiss() }
            VStack(alignment:.leading,spacing:1) {
                Text(verbatim:title).font(.headline).lineLimit(1)
                if pictures.count > 1 { Text(verbatim:"\(place + 1) of \(pictures.count)").shown().font(.caption.monospacedDigit()).foregroundStyle(.secondary) }
            }
            Spacer(minLength:8)
            if picture?.changeable == true {
                sign("crop.rotate","Cut or turn") { edit(drawing:false) }
                sign("pencil.tip.crop.circle","Draw") { edit(drawing:true) }
            }
            sign("trash",picture?.video == true ? "Remove this video" : "Remove this photo",remove)
        }
        .foregroundStyle(.white).padding(.horizontal,4).disabled(busy).background(.black)
    }

    private var bottom: some View {
        VStack(spacing:8) {
            if failed { Words("Couldn’t change this photo.").font(.footnote).foregroundStyle(.red) }
            if start.missing > 0 {
                Text("\(start.missing) of the chosen items couldn’t be opened.").shown().font(.footnote).foregroundStyle(.secondary)
            }
            if pictures.count > 1 { row }
            if let original, pictures.contains(where:{ $0.changeable && LinkedPhoto.canShrink($0.url) }) {
                Toggle(words:"Original",isOn:original).fixedSize().frame(maxWidth:.infinity,minHeight:36,alignment:.trailing).padding(.horizontal,14)
                    .accessibilityHint("Sends photos in full quality")
            }
            HStack(alignment:.bottom,spacing:6) {
                TextField("Add a message",text:$words,axis:.vertical).background(PicturePaste(use:nil,styles:styles)).focused($writing)
                    .autocorrectionDisabled().lineLimit(1...5).padding(.horizontal,14).padding(.vertical,9)
                    .background(Color(white:0.17),in:RoundedRectangle(cornerRadius:20))
                SendButton(action:send).disabled(busy || !ready)
            }.padding(.horizontal,8)
        }
        .foregroundStyle(.white).padding(.vertical,8).background(.black)
    }

    private var row: some View {
        ScrollViewReader { scroll in
            ScrollView(.horizontal) {
                HStack(spacing:6) {
                    ForEach(Array(pictures.enumerated()),id:\.element.id) { index, picture in
                        Button { withAnimation { current = picture.id } } label: {
                            Image(uiImage:picture.small).resizable().scaledToFill().frame(width:50,height:50)
                                .overlay { if picture.video { Image(systemName:"play.fill").shown().font(.caption).foregroundStyle(.white).shadow(radius:2) } }
                                .clipShape(RoundedRectangle(cornerRadius:8))
                                .overlay(RoundedRectangle(cornerRadius:8).stroke(picture.id == current ? Color.accentColor : .clear,lineWidth:2.5))
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain).accessibilityLabel("\(index + 1) of \(pictures.count)")
                        .accessibilityAddTraits(picture.id == current ? .isSelected : [])
                    }
                }.padding(.horizontal,10).padding(.vertical,2)
            }
            .scrollIndicators(.hidden).fixedSize(horizontal:false,vertical:true)
            .onChange(of:current,initial:true) { _,now in withAnimation { scroll.scrollTo(now,anchor:.center) } }
        }
    }

    private func sign(_ icon: String, _ name: StaticString, _ action: @escaping () -> Void) -> some View {
        Button(action:action) { Image(systemName:icon).shown().font(.title3).frame(width:44,height:48).contentShape(Rectangle()) }
            .buttonStyle(.plain).accessibilityLabel(ScreenCover.own(name))
    }

    private func remove() {
        guard let picture else { return }
        failed = false
        let next = pictures.indices.contains(place + 1) ? place + 1 : place - 1
        // The page beside it is in sight before this one goes.
        if pictures.indices.contains(next) { current = pictures[next].id }
        pictures.removeAll { $0.id == picture.id }
        picture.remove()
    }

    private func edit(drawing: Bool) {
        guard let picture, !busy else { return }
        writing = false
        failed = false
        busy = true
        Task {
            let made = await Task.detached(priority:.userInitiated) { () -> Editing? in
                let known = PhotoOriginals.of(picture.id)
                guard let file = known?.photo ?? (try? PendingMedia(importing:picture.url)),
                      let photo = EditedPhoto(file.url,side:2048) else { return nil }
                return Editing(id:picture.id,file:file,before:known?.edit ?? PhotoEdit(),drawing:drawing,photo:photo)
            }.value
            busy = false
            if let made { editing = made } else { failed = true }
        }
    }

    private func finish(_ work: Editing, _ edit: PhotoEdit) {
        editing = nil
        guard edit != work.before, let picture = pictures.first(where:{ $0.id == work.id }) else { return }
        busy = true
        Task {
            let made = await Task.detached(priority:.userInitiated) { () -> PastedPicture? in
                // As it was, also when that takes away what was changed before.
                if edit.none { return (try? Data(contentsOf:work.file.url)).flatMap { picture.changed($0,name:work.file.url.lastPathComponent) } }
                return EditedPhoto(work.file.url,side:4096).flatMap { picture.changed($0.jpeg(edit)) }
            }.value
            busy = false
            guard let made, let place = pictures.firstIndex(where:{ $0.id == work.id }) else { failed = true; return }
            if edit.none { PhotoOriginals.forget(work.id) } else { PhotoOriginals.keep(work.file,edit,for:work.id) }
            pictures[place] = made
        }
    }
}

private struct StillPage: View {
    let file: URL
    let tapped: () -> Void
    @State private var image: UIImage?

    var body: some View {
        ZStack { if let image { ZoomedPhoto(image:image,toggle:tapped) } else { ProgressView().tint(.white) } }
            .frame(maxWidth:.infinity,maxHeight:.infinity)
            .task(id:file) { image = await SmallPicture.still(file,2048) }
            // Only the photos nearby stay in memory.
            .onDisappear { image = nil }
    }
}
