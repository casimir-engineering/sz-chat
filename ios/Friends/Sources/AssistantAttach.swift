import PhotosUI
import SwiftUI

/// Opens what the paper clip of the Assistant offers: photos, the camera and files.
struct AssistantAttaching: ViewModifier {
    @ObservedObject var session: AssistantSession
    @Binding var open: Bool
    @EnvironmentObject private var core: Friends
    /// Chosen on the sheet, for when it is closed.
    @State private var way: Attaching.Way?
    @State private var photos = false
    @State private var picked = [PhotosPickerItem]()
    @State private var camera = false
    @State private var files = false

    private var room: Int { max(0,min(AssistantPictures.most - session.pictures.count,FileLimits.most - session.pictures.count - session.files.count)) }

    func body(content: Content) -> some View {
        content
            .coveredSheet(isPresented:$open,onDismiss:go) {
                AttachSheet(features:ChatFeatures([:],id:"you"),note:"What you attach goes to OpenRouter and the company that runs the model, also with your next questions.",
                            room:room,videos:false,full:"No more photos fit into this message.") { way = $0; open = false }
            }
            .photosPicker(isPresented:$photos,selection:$picked,maxSelectionCount:max(1,room),selectionBehavior:.ordered,matching:.images,preferredItemEncoding:.current)
            .onChange(of:picked) { _,all in
                guard !all.isEmpty else { return }
                picked = []
                session.attach(all.count,core:core) { place in (try? await all[place].loadTransferable(type:ImportedMedia.self)).map { .picture($0.pending) } }
            }
            .coveredFull(isPresented:$camera) {
                CameraPage(videos:false) { shot in
                    camera = false
                    if let shot { session.attach(1,core:core) { _ in .picture(shot) } }
                }.ignoresSafeArea().screenMark("Camera")
            }
            .fileImporter(isPresented:$files,allowedContentTypes:[.item],allowsMultipleSelection:true) { result in
                guard case .success(let all) = result else { session.problem = "Couldn’t open your files."; return }
                session.attach(all.count,core:core) { place in await Task.detached(priority:.userInitiated) { ChosenFile.open(all[place]) }.value }
            }
    }

    private func go() {
        guard let way else { return }
        self.way = nil
        switch way {
        case .gallery: photos = true
        case .camera: camera = true
        case .files: files = true
        case .latest(let shots): session.attach(shots.count,core:core) { place in await LatestPhotos.copy(shots[place]).map { .picture($0) } }
        }
    }
}

extension AssistantSession {
    /// Puts what was chosen into the message, one at a time. `open` gives each, or nil if it can't be opened.
    @MainActor func attach(_ count: Int, core: Friends, _ open: @escaping (Int) async -> ChosenFile.Found?) {
        guard let agent = active, count > 0 else { return }
        settled()
        let round = UUID(), account = core.folderAccount
        reading.insert(round)
        Task {
            var missing = 0, opened = 0, over = false, crowded = false
            for place in 0..<count {
                guard pictures.count + files.count < FileLimits.most else { over = true; break }
                let found = await open(place)
                // Another agent may have been chosen, or the chat cleared.
                guard reading.contains(round) else { return }
                opened += 1
                switch found {
                case nil: missing += 1
                case .file(let file): files.append(file)
                case .picture(let media):
                    guard pictures.count < AssistantPictures.most else { crowded = true; continue }
                    let kept = await Task.detached(priority:.userInitiated) { PastedPicture.keep(media,for:AssistantPictures.place(agent.id),account:account) }.value
                    guard reading.contains(round) else { kept?.remove(); return }
                    if let kept { pictures.append(kept) } else { missing += 1 }
                }
            }
            reading.remove(round)
            if crowded { problem = "A message can have up to \(AssistantPictures.most) pictures. The others weren’t added." }
            else if over { problem = "A message can have up to \(FileLimits.most) files. The others weren’t added." }
            else if missing > 0 { problem = opened == 1 ? "Couldn’t read this file." : missing == opened ? "Couldn’t read these files." : "\(missing) of \(opened) files couldn’t be read." }
            else if !pictures.isEmpty, await RouterModels.shared.sees(agent.model) == false, active == agent, !pictures.isEmpty, !busy { problem = AssistantPictures.blind }
        }
    }

    @MainActor func remove(_ file: Attachment) {
        files.removeAll { $0 === file }
        settled()
    }
}

/// A file, with what goes along of it.
struct FileCard: View {
    let name: String
    /// Nil while that isn't known.
    let note: String?
    var remove: (() -> Void)?

    var body: some View {
        HStack(spacing:8) {
            Image(systemName:"doc.fill").shown().foregroundStyle(.secondary)
            VStack(alignment:.leading,spacing:2) {
                Text(verbatim:name).font(.subheadline).lineLimit(1).truncationMode(.middle)
                if let note, !note.isEmpty { Text(verbatim:note).font(.caption).foregroundStyle(.secondary).multilineTextAlignment(.leading).fixedSize(horizontal:false,vertical:true) }
            }
            if let remove {
                Button(action:remove) { Image(systemName:"xmark.circle.fill").shown().font(.title3).foregroundStyle(.secondary).frame(minWidth:36,minHeight:44).contentShape(Rectangle()) }
                    .buttonStyle(.plain).accessibilityLabel("Remove \(name)")
            }
        }
        .padding(.leading,10).padding(.trailing,remove == nil ? 10 : 2).padding(.vertical,remove == nil ? 8 : 6)
        .frame(minHeight:remove == nil ? nil : 72)
    }
}

/// The files of a message that was sent, above its words.
struct SentFiles: View {
    let files: [Attachment]
    /// Nil while it isn't known.
    let takes: ModelTakes?

    var body: some View {
        let shares = takes.map { FileShare.of(files,$0) }
        VStack(alignment:.trailing,spacing:3) {
            ForEach(Array(files.enumerated()),id:\.offset) { place,file in
                FileCard(name:file.name,note:file.isGone ? "Attach it again to ask about it." : shares?[place].note)
                    .background(.regularMaterial,in:RoundedRectangle(cornerRadius:12)).frame(maxWidth:300,alignment:.trailing)
            }
        }.frame(maxWidth:.infinity,alignment:.trailing)
    }
}
