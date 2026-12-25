import AVFoundation
import Combine
import SwiftUI

/// Plays one voice message at a time.
@MainActor final class VoicePlayer: ObservableObject {
    static let shared = VoicePlayer()
    static let speeds: [Float] = [1, 1.5, 2]
    /// What is playing, or was paused.
    @Published private(set) var id: String?
    @Published private(set) var playing = false
    @Published private(set) var speed: Float
    private var player: AVAudioPlayer?
    private var part: ClosedRange<Double> = 0...0
    private var watch: Task<Void, Never>?
    private var call: AnyCancellable?

    private init() {
        let kept = UserDefaults.standard.float(forKey:"voiceSpeed")
        speed = Self.speeds.contains(kept) ? kept : 1
        call = DirectCalls.shared.$current.sink { [weak self] in if $0.state != .idle { self?.pause() } }
    }

    /// In seconds from the beginning of the recording.
    var time: Double { player?.currentTime ?? 0 }

    /// Starts, pauses or goes on. False if this can't be played.
    func toggle(_ next: String, bytes: Data? = nil, file: URL? = nil, part: ClosedRange<Double>? = nil, normalSpeed: Bool = false) -> Bool {
        if id == next, player != nil {
            if playing { pause() } else { play(normalSpeed) }
            return true
        }
        stop()
        guard DirectCalls.shared.current.state == .idle,
              let sound = bytes.flatMap({ try? AVAudioPlayer(data:$0,fileTypeHint:AVFileType.m4a.rawValue) })
                ?? file.flatMap({ try? AVAudioPlayer(contentsOf:$0) }) else { return false }
        sound.enableRate = true
        self.part = part ?? 0...sound.duration
        sound.currentTime = self.part.lowerBound
        player = sound
        id = next
        play(normalSpeed)
        return playing
    }

    private func play(_ normalSpeed: Bool) {
        guard let player else { return }
        let session = AVAudioSession.sharedInstance()
        try? session.setCategory(.playback,mode:.spokenAudio)
        try? session.setActive(true)
        player.rate = normalSpeed ? 1 : speed
        playing = player.play()
        guard playing else { stop(); return }
        watch?.cancel()
        watch = Task { [weak self] in
            while !Task.isCancelled {
                do { try await Task.sleep(for:.milliseconds(30)) } catch { return }
                guard let self, let player = self.player, self.playing else { return }
                if !player.isPlaying, player.currentTime > 0.05, player.currentTime < self.part.upperBound - 0.1 { self.pause(); return }
                if !player.isPlaying || player.currentTime >= self.part.upperBound { self.stop(); return }
            }
        }
    }

    func pause() {
        guard playing else { return }
        player?.pause()
        playing = false
        watch?.cancel()
        VoiceSession.leave()
    }

    func seek(_ time: Double) { player?.currentTime = min(max(time,part.lowerBound),max(part.lowerBound,part.upperBound - 0.05)) }

    func nextSpeed() {
        speed = Self.speeds[((Self.speeds.firstIndex(of:speed) ?? 0) + 1) % Self.speeds.count]
        UserDefaults.standard.set(speed,forKey:"voiceSpeed")
        player?.rate = speed
    }

    func stop() {
        pause()
        player = nil
        id = nil
    }
}

func voiceTime(_ seconds: Double) -> String {
    let whole = Int(max(0,seconds))
    return String(format:"%d:%02d",whole / 60,whole % 60)
}

/// The loudness as thin bars, as wide as there is room.
struct VoiceBars: Shape {
    let levels: [Float]
    var fromBottom = false

    func path(in rect: CGRect) -> Path {
        var path = Path()
        let count = Int((rect.width + 1) / 3)
        guard count > 0 else { return path }
        for bar in 0..<count {
            var level: Float = 0
            if !levels.isEmpty {
                let from = min(bar * levels.count / count,levels.count - 1)
                level = levels[from..<max(from + 1,min((bar + 1) * levels.count / count,levels.count))].max() ?? 0
            }
            let height = max(2,CGFloat(level) * rect.height)
            let top = fromBottom ? rect.maxY - height : rect.midY - height / 2
            path.addRoundedRect(in:CGRect(x:rect.minX + CGFloat(bar) * 3,y:top,width:2,height:height),cornerSize:CGSize(width:1,height:1))
        }
        return path
    }
}

/// A voice message in the chat.
struct VoiceBubble: View {
    let id: String
    let path: String?
    let seconds: Double
    let outgoing: Bool
    /// Asks for a recording that isn't on this device.
    let fetch: (() -> Void)?
    @ObservedObject private var player = VoicePlayer.shared
    @Environment(\.colorScheme) private var scheme
    @State private var shape: VoiceShape?
    @State private var broken = false
    @GestureState private var scrubbing = false

    private static var known: [String:VoiceShape] = [:]
    private var current: Bool { player.id == id }
    private var length: Double { shape?.length ?? seconds }
    private var width: CGFloat { 112 + 88 * CGFloat(min(max(length,2),30) - 2) / 28 }

    // Telegram's colours of voice messages, by day and by night.
    private var strong: AnyShapeStyle {
        guard outgoing else { return AnyShapeStyle(.tint) }
        return AnyShapeStyle(scheme == .dark ? Color.white : Color(uiColor:UIColor(rgb:0x3fc33b)))
    }
    private var weak: Color {
        if scheme == .dark { return .white.opacity(0.35) }
        return Color(uiColor:UIColor(rgb:outgoing ? 0x93d987 : 0xced9e0))
    }

    var body: some View {
        HStack(spacing:10) {
            Button(action:press) {
                ZStack {
                    Circle().fill(strong)
                    Image(systemName:path == nil ? (fetch == nil ? "waveform" : "arrow.down") : current && player.playing ? "pause.fill" : "play.fill")
                        .shown().font(.title3.weight(.semibold))
                        .foregroundStyle(outgoing && scheme == .dark ? Color(uiColor:UIColor(rgb:0x23547e)) : .white)
                }.frame(width:44,height:44).contentShape(Circle())
            }
            .buttonStyle(.plain).disabled(path == nil && fetch == nil)
            .accessibilityLabel(path == nil ? (fetch == nil ? "Voice message" : "Download voice message") : current && player.playing ? "Pause" : "Play voice message")
            .accessibilityValue(length > 0 ? voiceTime(length) : "")
            VStack(alignment:.leading,spacing:4) {
                TimelineView(.animation(minimumInterval:1 / 30,paused:!(current && player.playing) && !scrubbing)) { _ in
                    let done = current && length > 0 ? min(1,player.time / length) : 0
                    VoiceBars(levels:shape?.levels ?? [],fromBottom:true).fill(weak)
                        .overlay(alignment:.leading) {
                            VoiceBars(levels:shape?.levels ?? [],fromBottom:true).fill(strong)
                                .mask(alignment:.leading) { Rectangle().frame(width:width * done) }
                        }
                }
                .frame(width:width,height:18).contentShape(Rectangle())
                .background { if current { KeepsSwipe() } }
                .gesture(DragGesture(minimumDistance:6).updating($scrubbing) { _,state,_ in state = true }
                    .onChanged { player.seek(length * min(max($0.location.x / width,0),1)) },including:current ? .all : .none)
                .accessibilityHidden(true)
                HStack(spacing:8) {
                    TimelineView(.animation(minimumInterval:0.25,paused:!(current && player.playing))) { _ in
                        Text(verbatim:broken ? "Can’t be played" : length > 0 ? voiceTime(current ? player.time : length) : " ").shown()
                            .font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                    }
                    Spacer(minLength:0)
                    if current {
                        Button { player.nextSpeed() } label: {
                            Text(verbatim:"\(player.speed.formatted())×").shown().font(.caption2.bold().monospacedDigit())
                                .padding(.horizontal,7).padding(.vertical,2).background(weak.opacity(0.4),in:Capsule())
                                .padding(.vertical,6).padding(.leading,10).contentShape(Rectangle()).padding(.vertical,-6)
                        }
                        .buttonStyle(.plain).foregroundStyle(strong).accessibilityLabel("Speed").accessibilityValue("\(player.speed.formatted())")
                    }
                }.frame(width:width)
            }
        }
        .task(id:path) {
            guard let path, let folder = PrivateMedia.directory(of:path) else { return }
            if let known = Self.known[path] { shape = known; return }
            let file = URL(fileURLWithPath:path)
            let read = await Task.detached(priority:.utility) {
                PrivateMedia.inspect(file,below:folder) == .voice ? VoiceShape.read(file) : nil
            }.value
            guard let read else { return }
            if Self.known.count > 300 { Self.known = [:] }
            Self.known[path] = read
            shape = read
        }
    }

    private func press() {
        guard let path else { fetch?(); return }
        if current { _ = player.toggle(id); return }
        Task {
            // Read as a whole: it goes on playing when the phone locks and its files close.
            let bytes = await Task.detached(priority:.userInitiated) { () -> Data? in
                let file = URL(fileURLWithPath:path)
                guard let folder = PrivateMedia.directory(of:path), PrivateMedia.inspect(file,below:folder) == .voice else { return nil }
                return try? Data(contentsOf:file)
            }.value
            broken = bytes.map { !player.toggle(id,bytes:$0) && DirectCalls.shared.current.state == .idle } ?? true
        }
    }
}
