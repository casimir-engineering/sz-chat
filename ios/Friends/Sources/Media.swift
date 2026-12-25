import SwiftUI
import AVFoundation
import PhotosUI
import ImageIO
import QuickLook

struct ImportedMedia: Transferable {
    let pending: PendingMedia
    static var transferRepresentation: some TransferRepresentation {
        FileRepresentation(importedContentType:.movie) { source in
            ImportedMedia(pending:try PendingMedia(importing:source.file))
        }
        FileRepresentation(importedContentType:.image) { source in
            ImportedMedia(pending:try PendingMedia(importing:source.file))
        }
    }
}

private final class PlayerSurface: UIView {
    override class var layerClass: AnyClass { AVPlayerLayer.self }
}

private struct Movie: UIViewRepresentable {
    let player: AVPlayer
    func makeUIView(context: Context) -> UIView { PlayerSurface() }
    func updateUIView(_ view: UIView, context: Context) {
        (view.layer as? AVPlayerLayer)?.player = player
    }
}

private struct DocumentPreview: UIViewControllerRepresentable {
    let file: URL
    final class Source: NSObject, QLPreviewControllerDataSource {
        let file: URL
        init(_ file: URL) { self.file = file }
        func numberOfPreviewItems(in controller: QLPreviewController) -> Int { 1 }
        func previewController(_ controller: QLPreviewController, previewItemAt index: Int) -> QLPreviewItem { file as NSURL }
    }
    func makeCoordinator() -> Source { Source(file) }
    func makeUIViewController(context: Context) -> QLPreviewController {
        let controller = QLPreviewController()
        controller.dataSource = context.coordinator
        return controller
    }
    func updateUIViewController(_ controller: QLPreviewController, context: Context) {}
}

struct PendingBatch: Identifiable {
    let id = UUID()
    let media: [PendingMedia]
    var missing = 0
}

/// Several photos and videos, looked over before they are sent.
struct PendingBatchSheet: View {
    let batch: PendingBatch
    let conversation: String
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var phase
    @State private var removed: Set<UUID> = []
    @State private var pictures: [UUID:UIImage] = [:]

    var body: some View {
        let kept = batch.media.filter { !removed.contains($0.id) }
        NavigationStack {
            ScrollView {
                LazyVGrid(columns:[GridItem(.adaptive(minimum:104),spacing:6)],spacing:6) {
                    ForEach(kept) { item in
                        Color.secondary.opacity(0.15).aspectRatio(1,contentMode:.fit)
                            .overlay {
                                if let image = pictures[item.id] { Image(uiImage:image).resizable().scaledToFill() }
                            }
                            .overlay(alignment:.bottomLeading) {
                                if video(item) {
                                    Image(systemName:"play.fill").shown().foregroundStyle(.white).shadow(radius:2).padding(8)
                                }
                            }
                            .clipShape(RoundedRectangle(cornerRadius:10))
                            .accessibilityElement().accessibilityLabel(video(item) ? "Video" : "Photo")
                            .overlay(alignment:.topTrailing) {
                                Button { withAnimation { _ = removed.insert(item.id) } } label: {
                                    Image(systemName:"xmark.circle.fill").shown().font(.title2)
                                        .symbolRenderingMode(.palette).foregroundStyle(.white,.black.opacity(0.6)).padding(5)
                                }.accessibilityLabel("Remove")
                            }
                            .task { if pictures[item.id] == nil { pictures[item.id] = await Self.picture(item.url,video:video(item)) } }
                    }
                }.padding(12)
            }
            .screen("Preview",title:"Send to " + core.chat.object("header").text("title"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement:.cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement:.confirmationAction) {
                    Button("Send \(kept.count)") { core.send(kept,to:conversation); dismiss() }
                        .disabled(core.chat.text("conversation_id") != conversation)
                }
            }
            .safeAreaInset(edge:.bottom) {
                VStack(spacing:6) {
                    if batch.missing > 0 {
                        Text("\(batch.missing) of the chosen items couldn’t be opened. Try sending \(batch.missing == 1 ? "it" : "them") with Files.")
                    }
                    Words("The original files may contain location and camera details.").foregroundStyle(.secondary)
                }.font(.footnote).padding().multilineTextAlignment(.center)
            }
            .onChange(of:kept.isEmpty) { _,empty in if empty { dismiss() } }
        }
        .overlay { if phase != .active { Color(uiColor:.systemBackground).ignoresSafeArea() } }
        .onChange(of:core.ready) { _,ready in if !ready { dismiss() } }
    }

    private func video(_ item: PendingMedia) -> Bool { PrivateMedia.videos.contains(item.url.pathExtension.lowercased()) }

    private static func picture(_ url: URL, video: Bool) async -> UIImage? {
        guard video else { return await BubblePictures.load(url.path) }
        let frames = AVAssetImageGenerator(asset:AVURLAsset(url:url))
        frames.appliesPreferredTrackTransform = true
        frames.maximumSize = CGSize(width:600,height:600)
        return (try? await frames.image(at:.zero).image).map { UIImage(cgImage:$0) }
    }
}

struct PrivatePreview: View {
    let path: String
    var name = ""
    var pending: PendingMedia? = nil
    var conversation: String? = nil
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var phase
    @ObservedObject private var phone = DirectCalls.shared
    @State private var image: UIImage?
    /// The photo in sight, once another one was swiped to.
    @State private var turned: String?
    @State private var others: [String:UIImage] = [:]
    @State private var text: String?
    private var document: Bool {
        pending == nil && PrivateMedia.directory(of:path) != nil && QLPreviewController.canPreview(URL(fileURLWithPath:path) as NSURL)
    }
    /// The photos of the chat this one is in, oldest first.
    private var photos: [MessageContent] {
        guard pending == nil else { return [] }
        let found = core.chat.rows("items").map(MessageContent.init).filter { $0.picture != nil && !$0.sticker }
        return found.contains { $0.path == path } ? found : []
    }
    private var current: String { turned ?? path }
    private var title: String { photos.first { $0.path == current }?.name ?? name }
    private func tapped() {
        guard !voiceOver else { return }
        withAnimation(reduced ? nil : .easeInOut(duration:0.2)) { controls.toggle() }
    }
    @State private var loading = true
    @State private var player: AVAudioPlayer?
    @State private var movie: AVPlayer?
    @State private var playing = false
    @State private var position = 0.0
    @State private var duration = 0.0
    @State private var scanning = false
    @State private var controls = true
    @Environment(\.accessibilityReduceMotion) private var reduced
    @Environment(\.accessibilityVoiceOverEnabled) private var voiceOver

    var body: some View {
        NavigationStack {
            ZStack {
                if loading { ProgressView() }
                else if let movie {
                    VStack { Movie(player:movie); transport }
                } else if player != nil {
                    VStack(spacing:30) {
                        Image(systemName:"waveform").shown().font(.system(size:66)).foregroundStyle(.tint)
                        transport
                    }
                } else if let image {
                    Group {
                        if photos.count > 1 {
                            TabView(selection:Binding(get:{ current },set:{ turned = $0 })) {
                                ForEach(photos,id:\.path) { photo in
                                    let file = photo.path ?? ""
                                    PhotoPage(path:file,image:file == path ? image : others[file],tapped:tapped) { others[file] = $0 }
                                        .tag(file)
                                }
                            }.tabViewStyle(.page(indexDisplayMode:.never))
                                .onChange(of:current) { _,now in if now == photos.first?.path && core.chat.flag("has_earlier") { core.earlier() } }
                        } else { ZoomedPhoto(image:image,toggle:tapped) }
                    }
                    .ignoresSafeArea()
                    .onChange(of:voiceOver) { _,active in if active { controls = true } }
                    .background(Color.black.ignoresSafeArea())
                    .overlay(alignment:.bottom) {
                        if controls {
                            Button { scanning = true } label: {
                                Label("Text & QR",systemImage:"text.viewfinder").shown()
                                    .font(.subheadline.weight(.semibold)).frame(minHeight:44).padding(.horizontal,16)
                            }
                            .foregroundStyle(.white).background(.black.opacity(0.78),in:Capsule())
                            .overlay(Capsule().stroke(.white.opacity(0.25))).padding(.bottom,12)
                        }
                    }
                    .coveredSheet(isPresented:$scanning) {
                        if let bitmap = (current == path ? image : others[current])?.cgImage { ImageScan(image:bitmap) }
                    }
                } else if let text { ScrollView { Text(verbatim:text).padding() } }
                else if document { DocumentPreview(file:URL(fileURLWithPath:path)).ignoresSafeArea(edges:.bottom) }
                else { ContentUnavailableView("No preview", systemImage:"doc", description:Text("Share the file to open it in another app.")).shown() }
            }
            .screen("Preview",title:pending == nil ? title.nonempty ?? "Preview" : "Send to " + core.chat.object("header").text("title"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar(controls ? .visible : .hidden, for:.navigationBar)
            .toolbarColorScheme(image == nil ? nil : .dark,for:.navigationBar)
            .toolbar {
                ToolbarItem(placement:.cancellationAction) { Button(pending == nil ? "Done" : "Cancel") { dismiss() } }
                if pending == nil && PrivateMedia.directory(of:path) != nil {
                    ToolbarItem(placement:.primaryAction) {
                        ShareLink(item:URL(fileURLWithPath:current)) { Label("Share",systemImage:"square.and.arrow.up").shown() }
                    }
                }
                if let pending, let conversation {
                    ToolbarItem(placement:.confirmationAction) {
                        Button(words:"Send") { pause(); core.send([pending], to:conversation); dismiss() }
                            .disabled((image == nil && movie == nil) || core.chat.text("conversation_id") != conversation)
                    }
                }
            }
            .safeAreaInset(edge:.bottom) {
                if pending != nil && controls {
                    Words("The original file may contain location and camera details.").font(.footnote)
                        .foregroundStyle(image == nil ? Color.secondary : .white).padding().multilineTextAlignment(.center)
                }
            }
        }
        .overlay { if phase != .active { Color(uiColor:.systemBackground).ignoresSafeArea() } }
        .onChange(of:phase) { _, value in if value != .active { pause() } }
        .onChange(of:core.ready) { _, ready in if !ready { dismiss() } }
        .onChange(of:phone.current.state) { _, value in if value != .idle { pause() } }
        .onDisappear { pause(); movie?.replaceCurrentItem(with:nil) }
        .task(id:path) {
            defer { loading = false }
            image = nil
            controls = true
            scanning = false
            let file = URL(fileURLWithPath:path)
            let directory = pending == nil ? PrivateMedia.directory(of:path) ?? PrivateMedia.root.appendingPathComponent("received") : PendingMedia.staging
            let preview = await Task.detached(priority:.userInitiated) { Self.read(file, directory:directory) }.value
            guard !Task.isCancelled else { return }
            image = preview.0
            text = preview.1
            if let bytes = preview.2 {
                player = try? AVAudioPlayer(data:bytes, fileTypeHint:AVFileType.m4a.rawValue)
                duration = player?.duration ?? 0
            }
            if preview.3 {
                let asset = AVURLAsset(url:file, options:[
                    AVURLAssetReferenceRestrictionsKey: AVAssetReferenceRestrictions.forbidAll.rawValue,
                    AVURLAssetAllowsCellularAccessKey:false,
                    AVURLAssetAllowsExpensiveNetworkAccessKey:false,
                    AVURLAssetAllowsConstrainedNetworkAccessKey:false
                ])
                guard let length = try? await asset.load(.duration).seconds, length.isFinite && length > 0,
                      (try? await asset.load(.isPlayable)) == true, !Task.isCancelled else { return }
                let viewer = AVPlayer(playerItem:AVPlayerItem(asset:asset))
                viewer.allowsExternalPlayback = false
                duration = length
                movie = viewer
            }
        }
    }

    private func pause() { movie?.pause(); player?.pause(); playing = false }

    private var transport: some View {
        HStack {
            Button {
                if playing { pause() }
                else {
                    if position >= duration - 0.05 { seek(0) }
                    VoicePlayer.shared.pause()
                    movie?.play()
                    player?.play()
                    playing = true
                }
            } label: { Image(systemName:playing ? "pause.circle.fill" : "play.circle.fill").shown().font(.largeTitle) }
            .accessibilityLabel(playing ? "Pause" : "Play")
            Slider(value:Binding(get:{ position }, set:seek), in:0...max(0.001,duration))
                .accessibilityLabel("Playback position")
            Text(Duration.seconds(max(0,duration-position)).formatted(.time(pattern:.minuteSecond(padMinuteToLength:1))))
                .font(.footnote.monospacedDigit())
        }
        .padding()
        .task {
            while !Task.isCancelled {
                if let player {
                    position = player.currentTime
                    playing = player.isPlaying
                } else if let movie {
                    let time = movie.currentTime().seconds
                    if time.isFinite { position = time }
                    playing = movie.timeControlStatus != .paused
                }
                do { try await Task.sleep(for:.milliseconds(200)) } catch { return }
            }
        }
    }

    private func seek(_ time: Double) {
        position = time
        movie?.seek(to:CMTime(seconds:time, preferredTimescale:600))
        player?.currentTime = time
    }

    nonisolated static func read(_ file: URL, directory: URL) -> (UIImage?, String?, Data?, Bool) {
        let none: (UIImage?, String?, Data?, Bool) = (nil,nil,nil,false)
        switch PrivateMedia.inspect(file, below:directory) {
        case .video: return (nil,nil,nil,true)
        case .voice: return (nil,nil,try? Data(contentsOf:file),false)
        case .text:
            guard let handle = try? FileHandle(forReadingFrom:file) else { return none }
            defer { try? handle.close() }
            guard let bytes = try? handle.read(upToCount:65537) else { return none }
            return (nil,String(decoding:bytes.prefix(65536), as:UTF8.self) + (bytes.count > 65536 ? "\n… (preview)" : ""),nil,false)
        case .photo:
            let options: [CFString:Any] = [kCGImageSourceCreateThumbnailFromImageAlways:true,
                kCGImageSourceCreateThumbnailWithTransform:true,kCGImageSourceThumbnailMaxPixelSize:2400]
            guard let source = CGImageSourceCreateWithURL(file as CFURL,nil),
                  let image = CGImageSourceCreateThumbnailAtIndex(source,0,options as CFDictionary) else { return none }
            return (UIImage(cgImage:image),nil,nil,false)
        case nil: return none
        }
    }
}

/// One of the photos to swipe through. It keeps its picture only while it is near.
private struct PhotoPage: View {
    let path: String
    let image: UIImage?
    let tapped: () -> Void
    let loaded: (UIImage?) -> Void
    var body: some View {
        ZStack {
            Color.black
            if let image { ZoomedPhoto(image:image,toggle:tapped) } else { ProgressView().tint(.white) }
        }
        .ignoresSafeArea()
        .task {
            guard image == nil else { return }
            let file = URL(fileURLWithPath:path)
            guard let directory = PrivateMedia.directory(of:path) else { return }
            let read = await Task.detached(priority:.userInitiated) { PrivatePreview.read(file,directory:directory).0 }.value
            if !Task.isCancelled { loaded(read) }
        }
        .onDisappear { loaded(nil) }
    }
}
