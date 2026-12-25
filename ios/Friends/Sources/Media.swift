import SwiftUI
import AVFoundation
import PhotosUI
import QuickLook

struct ImportedMedia: Transferable {
    let pending: PendingMedia
    static var transferRepresentation: some TransferRepresentation {
        FileRepresentation(importedContentType:.movie) { source in
            ImportedMedia(pending:try PendingMedia(importing:source.file))
        }
        FileRepresentation(importedContentType:.image) { source in
            guard let pending = PendingMedia.opening(source.file) else { throw PendingMedia.Failure.unsupported }
            return ImportedMedia(pending:pending)
        }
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

/// A voice message, a text or another file of the chat. Photos and videos have the viewer.
struct PrivatePreview: View {
    let path: String
    var name = ""
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var phase
    @ObservedObject private var phone = DirectCalls.shared
    @State private var text: String?
    @State private var loading = true
    @State private var player: AVAudioPlayer?
    @State private var playing = false
    @State private var position = 0.0
    private var file: URL { URL(fileURLWithPath:path) }
    private var document: Bool { PrivateMedia.directory(of:path) != nil && QLPreviewController.canPreview(file as NSURL) }

    var body: some View {
        NavigationStack {
            ZStack {
                if loading { ProgressView() }
                else if let player {
                    VStack(spacing:30) {
                        Image(systemName:"waveform").shown().font(.system(size:66)).foregroundStyle(.tint)
                        transport(player)
                    }
                } else if let text { ScrollView { Text(verbatim:text).padding() } }
                else if document { DocumentPreview(file:file).ignoresSafeArea(edges:.bottom) }
                else { ContentUnavailableView("No preview", systemImage:"doc", description:Text("Share the file to open it in another app.")).shown() }
            }
            .screen("Preview",title:name.nonempty ?? "Preview")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement:.cancellationAction) { Button("Done") { dismiss() } }
                if PrivateMedia.directory(of:path) != nil {
                    ToolbarItem(placement:.primaryAction) { ShareLink(item:file) { Label("Share",systemImage:"square.and.arrow.up").shown() } }
                }
            }
        }
        .overlay { if phase != .active { Color(uiColor:.systemBackground).ignoresSafeArea() } }
        .onChange(of:phase) { _, value in if value != .active { pause() } }
        .onChange(of:core.ready) { _, ready in if !ready { dismiss() } }
        .onChange(of:phone.current.state) { _, value in if value != .idle { pause() } }
        .onDisappear { pause() }
        .task(id:path) {
            defer { loading = false }
            guard let directory = PrivateMedia.directory(of:path) else { return }
            let file = file
            let read = await Task.detached(priority:.userInitiated) { Self.read(file, directory:directory) }.value
            guard !Task.isCancelled else { return }
            text = read.0
            player = read.1.flatMap { try? AVAudioPlayer(data:$0, fileTypeHint:AVFileType.m4a.rawValue) }
        }
    }

    private func pause() { player?.pause(); playing = false }

    private func transport(_ player: AVAudioPlayer) -> some View {
        HStack {
            Button {
                if playing { pause() }
                else {
                    if position >= player.duration - 0.05 { seek(0) }
                    VoicePlayer.shared.pause()
                    player.play()
                    playing = true
                }
            } label: { Image(systemName:playing ? "pause.circle.fill" : "play.circle.fill").shown().font(.largeTitle) }
            .accessibilityLabel(playing ? "Pause" : "Play")
            Slider(value:Binding(get:{ position }, set:seek), in:0...max(0.001,player.duration))
                .accessibilityLabel("Playback position")
            Text(Duration.seconds(max(0,player.duration-position)).formatted(.time(pattern:.minuteSecond(padMinuteToLength:1))))
                .font(.footnote.monospacedDigit())
        }
        .padding()
        .task {
            while !Task.isCancelled {
                position = player.currentTime
                playing = player.isPlaying
                do { try await Task.sleep(for:.milliseconds(200)) } catch { return }
            }
        }
    }

    private func seek(_ time: Double) {
        position = time
        player?.currentTime = time
    }

    nonisolated private static func read(_ file: URL, directory: URL) -> (String?, Data?) {
        switch PrivateMedia.inspect(file, below:directory) {
        case .voice: return (nil,try? Data(contentsOf:file))
        case .text:
            guard let handle = try? FileHandle(forReadingFrom:file) else { return (nil,nil) }
            defer { try? handle.close() }
            guard let bytes = try? handle.read(upToCount:65537) else { return (nil,nil) }
            return (String(decoding:bytes.prefix(65536), as:UTF8.self) + (bytes.count > 65536 ? "\n… (preview)" : ""),nil)
        default: return (nil,nil)
        }
    }
}
