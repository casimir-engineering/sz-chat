import AVFoundation
import Photos
import PhotosUI
import SwiftUI
import UniformTypeIdentifiers

/// What is under way behind the paper clip of a chat.
struct Attaching {
    /// The account whose draft is being read.
    var reading: String?
    enum Way { case gallery, camera, files, latest([PHAsset]) }
    enum Source { case picked([PhotosPickerItem]), latest([PHAsset]), shot(PendingMedia) }
    struct Given: Identifiable { let id = UUID(); let source: Source }

    var sheet = false
    /// Chosen on the sheet, for when it is closed.
    var way: Way?
    var camera = false
    var given: Given?
    /// The copying that is under way. Another one, or none, once the person has stopped it.
    var round: UUID?
    var looking: PreviewStart?
}

/// The latest photos of this iPhone, its camera, its gallery and its files. Only the latest photos need to be allowed,
/// and only a tap asks for that.
struct AttachSheet: View {
    let features: ChatFeatures
    let note: String
    /// How many more photos and videos fit into the message.
    let room: Int
    var videos = true
    /// Said in place of the photos when there is no room.
    var full: StaticString = "One message can have up to 20 photos and videos. Send these first."
    let choose: (Attaching.Way) -> Void
    @StateObject private var library = LatestPhotos()
    @ObservedObject private var phone = DirectCalls.shared
    @State private var picked = [PHAsset]()
    @State private var cameraOff = false
    @State private var size = PresentationDetent.fraction(0.65)
    @Environment(\.scenePhase) private var phase
    @Environment(\.openURL) private var openURL

    private var sees: Bool { features.photo && room > 0 && library.access != .none }

    var body: some View {
        VStack(spacing:0) {
            if !note.isEmpty { Text(verbatim:note).font(.footnote).foregroundStyle(.secondary).multilineTextAlignment(.center).padding([.horizontal,.top],16) }
            if features.photo { photos }
            Divider()
            if picked.isEmpty { ways } else { chosen }
        }
        .padding(.top,14)
        .frame(maxHeight:.infinity,alignment:.bottom)
        .presentationDetents(sees ? [.fraction(0.65),.large] : [.height(features.photo ? 300 : 170)],selection:sees ? $size : .constant(.height(features.photo ? 300 : 170)))
        .presentationDragIndicator(.visible)
        .screenMark("Attach")
        .overlay { if phase != .active && !library.asking { Color(uiColor:.systemBackground).ignoresSafeArea() } }
        .onAppear { library.look(videos:features.file && videos) }
        .onChange(of:phase) { _,now in if now == .active { library.look(videos:features.file && videos) } }
        .onChange(of:library.shots) { _,shots in
            let there = Set(shots.map(\.localIdentifier))
            picked.removeAll { !there.contains($0.localIdentifier) }
        }
        .alert(Text(verbatim:ScreenCover.own("Camera is off")),isPresented:$cameraOff) {
            Button(words:"Open Settings",action:settings)
            Button(words:"Not now",role:.cancel) {}
        } message: { Words("To take photos here, allow the camera for SZ Chat in Settings.") }
    }

    private func settings() { if let url = URL(string:UIApplication.openSettingsURLString) { openURL(url) } }

    @ViewBuilder private var photos: some View {
        if room <= 0 {
            hint(full)
        } else if library.access == .none, !library.askable {
            hint("To see your latest photos here, allow photos for SZ Chat in Settings.") {
                Button(words:"Open Settings",action:settings)
            }
        } else if library.access == .none {
            hint("See your latest photos here when you allow SZ Chat to show them.") {
                Button(words:"Show my photos") { library.ask(videos:features.file && videos) }
            }
        } else {
            ScrollView {
                if library.access == .some {
                    VStack(spacing:4) {
                        Words("Only the photos you allowed are shown.").font(.footnote).foregroundStyle(.secondary)
                        Button(words:"Allow more photos") { library.more() }.font(.footnote.bold())
                    }.padding(.vertical,8)
                } else if library.shots.isEmpty && library.read {
                    Words("No photos here yet.").foregroundStyle(.secondary).padding(.vertical,40)
                }
                LazyVGrid(columns:[GridItem(.adaptive(minimum:104),spacing:3)],spacing:3) {
                    ForEach(library.shots,id:\.localIdentifier) { shot in
                        ShotTile(shot:shot,place:picked.firstIndex(of:shot)) {
                            if let place = picked.firstIndex(of:shot) { picked.remove(at:place) }
                            else if picked.count < room { picked.append(shot) }
                        }
                    }
                }.padding(3)
            }
        }
    }

    private func hint(_ text: StaticString, @ViewBuilder _ more: () -> some View = { EmptyView() }) -> some View {
        VStack(spacing:12) {
            Words(text).foregroundStyle(.secondary).multilineTextAlignment(.center)
            more()
        }.padding(.horizontal,28).frame(maxHeight:.infinity)
    }

    private var ways: some View {
        HStack(spacing:0) {
            if features.photo && room > 0 {
                way("Gallery","photo.on.rectangle") { choose(.gallery) }
                if UIImagePickerController.isSourceTypeAvailable(.camera) {
                    way("Camera","camera.fill") {
                        if [.denied,.restricted].contains(AVCaptureDevice.authorizationStatus(for:.video)) { cameraOff = true } else { choose(.camera) }
                    }.disabled(phone.current.state != .idle)
                }
            }
            if features.file { way("Files","doc.fill") { choose(.files) } }
        }.padding(.vertical,10).frame(height:98)
    }

    private func way(_ name: StaticString, _ icon: String, _ action: @escaping () -> Void) -> some View {
        Button(action:action) {
            VStack(spacing:5) {
                Image(systemName:icon).shown().font(.title3).foregroundStyle(.white).frame(width:48,height:48).background(Color.accentColor,in:Circle())
                Words(name).font(.footnote).foregroundStyle(.secondary)
            }.frame(maxWidth:.infinity).contentShape(Rectangle())
        }.buttonStyle(.plain)
    }

    private var chosen: some View {
        HStack {
            Button(words:"Clear") { picked = [] }
            Text(picked.count < room ? "\(picked.count) selected" : "\(picked.count) selected, no more fit").shown()
                .foregroundStyle(.secondary).frame(maxWidth:.infinity)
            Button(words:"Next") { choose(.latest(picked)) }.buttonStyle(.borderedProminent)
        }.padding(.horizontal,16).frame(height:98)
    }
}

private struct ShotTile: View {
    let shot: PHAsset
    let place: Int?
    let toggle: () -> Void
    @State private var picture: UIImage?
    @State private var request: PHImageRequestID?

    var body: some View {
        Button(action:toggle) {
            Color.secondary.opacity(0.15).aspectRatio(1,contentMode:.fit)
                .overlay { if let picture { Image(uiImage:picture).resizable().scaledToFill() } }
                .clipShape(RoundedRectangle(cornerRadius:place == nil ? 4 : 10)).scaleEffect(place == nil ? 1 : 0.88)
                .overlay(alignment:.bottomLeading) {
                    if shot.mediaType == .video {
                        Text(verbatim:voiceTime(shot.duration)).shown().font(.caption2).foregroundStyle(.white)
                            .padding(.horizontal,7).padding(.vertical,2).background(.black.opacity(0.5),in:Capsule()).padding(5)
                    }
                }
                .overlay(alignment:.topTrailing) {
                    Circle().fill(place == nil ? Color.black.opacity(0.2) : .accentColor).overlay(Circle().stroke(.white,lineWidth:1.5))
                        .overlay { if let place { Text(verbatim:"\(place + 1)").shown().font(.footnote.bold()).foregroundStyle(.white) } }
                        .frame(width:24,height:24).padding(5)
                }
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain).animation(.snappy(duration:0.2),value:place)
        .accessibilityLabel(shot.mediaType == .video ? "Video, \(voiceTime(shot.duration))" : "Photo")
        .accessibilityAddTraits(place == nil ? [] : .isSelected)
        .onAppear {
            guard picture == nil, request == nil else { return }
            let options = PHImageRequestOptions()
            options.isNetworkAccessAllowed = true
            request = PHImageManager.default().requestImage(for:shot,targetSize:CGSize(width:320,height:320),contentMode:.aspectFill,options:options) { image, _ in
                if let image { picture = image }
            }
        }
        .onDisappear {
            if let request { PHImageManager.default().cancelImageRequest(request) }
            request = nil
            picture = nil
        }
    }
}

/// The photos and videos of this iPhone that the person lets the app see, the latest first.
final class LatestPhotos: NSObject, ObservableObject, PHPhotoLibraryChangeObserver {
    enum Access { case none, some, all }
    @Published private(set) var access = LatestPhotos.now
    @Published private(set) var shots = [PHAsset]()
    @Published private(set) var read = false
    /// While iOS asks, the sheet stays readable behind the question.
    @Published private(set) var asking = false
    private var videos = false
    private var watching = false

    private static var now: Access {
        switch PHPhotoLibrary.authorizationStatus(for:.readWrite) {
        case .authorized: .all
        case .limited: .some
        default: .none
        }
    }

    var askable: Bool { PHPhotoLibrary.authorizationStatus(for:.readWrite) == .notDetermined }

    func ask(videos: Bool) {
        asking = true
        PHPhotoLibrary.requestAuthorization(for:.readWrite) { _ in
            DispatchQueue.main.async { self.asking = false; self.look(videos:videos) }
        }
    }

    func look(videos: Bool) {
        self.videos = videos
        access = Self.now
        guard access != .none else { shots = []; return }
        // Before it is allowed, watching would ask by itself.
        if !watching { watching = true; PHPhotoLibrary.shared().register(self) }
        DispatchQueue.global(qos:.userInitiated).async {
            let options = PHFetchOptions()
            options.sortDescriptors = [NSSortDescriptor(key:"creationDate",ascending:false)]
            options.fetchLimit = 2000
            options.predicate = videos ? NSPredicate(format:"mediaType == %d || mediaType == %d",PHAssetMediaType.image.rawValue,PHAssetMediaType.video.rawValue)
                : NSPredicate(format:"mediaType == %d",PHAssetMediaType.image.rawValue)
            let found = PHAsset.fetchAssets(with:options)
            let all = found.objects(at:IndexSet(integersIn:0..<found.count))
            DispatchQueue.main.async { self.shots = all; self.read = true }
        }
    }

    func photoLibraryDidChange(_ change: PHChange) { DispatchQueue.main.async { self.look(videos:self.videos) } }

    func more() {
        guard var page = UIApplication.shared.connectedScenes.compactMap({ ($0 as? UIWindowScene)?.keyWindow }).first?.rootViewController else { return }
        while let next = page.presentedViewController, !next.isBeingDismissed { page = next }
        PHPhotoLibrary.shared().presentLimitedLibraryPicker(from:page)
    }

    deinit { if watching { PHPhotoLibrary.shared().unregisterChangeObserver(self) } }

    /// A copy of the whole photo or video, written piece by piece. Nil if it can’t be had.
    static func copy(_ shot: PHAsset) async -> PendingMedia? {
        let all = PHAssetResource.assetResources(for:shot)
        let kinds: [PHAssetResourceType] = shot.mediaType == .video ? [.fullSizeVideo,.video] : [.fullSizePhoto,.photo,.alternatePhoto]
        let ways = kinds.compactMap { kind in all.first { $0.type == kind } }
        func form(_ resource: PHAssetResource) -> String {
            UTType(resource.uniformTypeIdentifier)?.preferredFilenameExtension ?? URL(fileURLWithPath:resource.originalFilename).pathExtension.lowercased()
        }
        guard let best = ways.first(where:{ (PrivateMedia.photos + PrivateMedia.videos).contains(form($0)) }) ?? ways.first else { return nil }
        let file = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString + "." + form(best))
        defer { try? FileManager.default.removeItem(at:file) }
        let options = PHAssetResourceRequestOptions()
        options.isNetworkAccessAllowed = true
        do { try await PHAssetResourceManager.default().writeData(for:best,toFile:file,options:options) } catch { return nil }
        return await Task.detached(priority:.userInitiated) { PendingMedia.opening(file) }.value
    }
}

/// The camera of iOS, for a photo or, where `videos` can be sent, a video.
struct CameraPage: UIViewControllerRepresentable {
    let videos: Bool
    /// Nil once it is closed without a photo.
    let taken: (PendingMedia?) -> Void

    func makeCoordinator() -> Taker { Taker(taken) }
    func makeUIViewController(context: Context) -> UIImagePickerController {
        let camera = UIImagePickerController()
        camera.sourceType = .camera
        camera.mediaTypes = [UTType.image.identifier] + (videos ? [UTType.movie.identifier] : [])
        camera.videoQuality = .typeHigh
        camera.delegate = context.coordinator
        return camera
    }
    func updateUIViewController(_ camera: UIImagePickerController, context: Context) {}

    final class Taker: NSObject, UIImagePickerControllerDelegate, UINavigationControllerDelegate {
        let taken: (PendingMedia?) -> Void
        init(_ taken: @escaping (PendingMedia?) -> Void) { self.taken = taken }

        func imagePickerControllerDidCancel(_ camera: UIImagePickerController) { taken(nil) }
        func imagePickerController(_ camera: UIImagePickerController, didFinishPickingMediaWithInfo info: [UIImagePickerController.InfoKey:Any]) {
            let film = info[.mediaURL] as? URL
            let image = info[.originalImage] as? UIImage
            camera.view.isUserInteractionEnabled = false
            DispatchQueue.global(qos:.userInitiated).async {
                var media: PendingMedia?
                if let film {
                    media = try? PendingMedia(importing:film)
                    try? FileManager.default.removeItem(at:film)
                } else if let bytes = image?.jpegData(compressionQuality:0.9), let made = try? PendingMedia(name:"Photo.jpg"),
                          (try? bytes.write(to:made.url,options:[.atomic,.completeFileProtection])) != nil { media = made }
                DispatchQueue.main.async {
                    if media == nil { Friends.shared.notice = "This couldn’t be saved. Try again." }
                    self.taken(media)
                }
            }
        }
    }
}
