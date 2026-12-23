import SwiftUI
import AVFoundation
import PhotosUI
import ImageIO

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

struct PrivatePreview: View {
    let path: String
    var pending: PendingMedia? = nil
    var conversation: String? = nil
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var phase
    @ObservedObject private var phone = DirectCalls.shared
    @State private var image: UIImage?
    @State private var text: String?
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
                        Image(systemName:"waveform").font(.system(size:66)).foregroundStyle(.tint)
                        transport
                    }
                } else if let image {
                    ZoomedPhoto(image:image) {
                        guard !voiceOver else { return }
                        withAnimation(reduced ? nil : .easeInOut(duration:0.2)) { controls.toggle() }
                    }
                    .ignoresSafeArea()
                    .onChange(of:voiceOver) { _,active in if active { controls = true } }
                    .background(Color.black.ignoresSafeArea())
                    .overlay(alignment:.bottom) {
                        if controls {
                            Button { scanning = true } label: {
                                Label("Text & QR",systemImage:"text.viewfinder")
                                    .font(.subheadline.weight(.semibold)).frame(minHeight:44).padding(.horizontal,16)
                            }
                            .foregroundStyle(.white).background(.black.opacity(0.78),in:Capsule())
                            .overlay(Capsule().stroke(.white.opacity(0.25))).padding(.bottom,12)
                        }
                    }
                    .sheet(isPresented:$scanning) {
                        if let bitmap = image.cgImage { ImageScan(image:bitmap) }
                    }
                } else if let text { ScrollView { Text(verbatim:text).padding() } }
                else { ContentUnavailableView("No private preview", systemImage:"doc", description:Text("This file stays in SZ Chat.")) }
            }
            .navigationTitle(pending == nil ? "Preview" : "Send to " + core.chat.object("header").text("title"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar(controls ? .visible : .hidden, for:.navigationBar)
            .toolbarColorScheme(image == nil ? nil : .dark,for:.navigationBar)
            .toolbar {
                ToolbarItem(placement:.cancellationAction) { Button(pending == nil ? "Done" : "Cancel") { dismiss() } }
                if let pending, let conversation {
                    ToolbarItem(placement:.confirmationAction) {
                        Button("Send") { pause(); core.send(pending, to:conversation); dismiss() }
                            .disabled((image == nil && movie == nil) || core.chat.text("conversation_id") != conversation)
                    }
                }
            }
            .safeAreaInset(edge:.bottom) {
                if pending != nil && controls {
                    Text("The original file may contain location and camera details.").font(.footnote)
                        .foregroundStyle(image == nil ? Color.secondary : .white).padding().multilineTextAlignment(.center)
                }
            }
        }
        .privacySensitive()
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
            let directory = pending == nil ? PrivateMedia.root.appendingPathComponent("received") : PendingMedia.staging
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
                    movie?.play()
                    player?.play()
                    playing = true
                }
            } label: { Image(systemName:playing ? "pause.circle.fill" : "play.circle.fill").font(.largeTitle) }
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
