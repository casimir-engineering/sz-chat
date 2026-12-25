import AVFoundation
import SwiftUI

/// Plays one video of the viewer or the preview.
@MainActor final class FilmPlayer: ObservableObject {
    @Published private(set) var player: AVPlayer?
    @Published private(set) var playing = false
    @Published private(set) var broken = false
    @Published private(set) var position = 0.0
    @Published private(set) var length = 0.0
    private var file: URL?
    private var follow: Task<Void, Never>?
    private var sounded = false

    /// Only what is in the file itself, nothing it may point to.
    static func asset(_ file: URL) -> AVURLAsset {
        AVURLAsset(url:file,options:[
            AVURLAssetReferenceRestrictionsKey:AVAssetReferenceRestrictions.forbidAll.rawValue,
            AVURLAssetAllowsCellularAccessKey:false,AVURLAssetAllowsExpensiveNetworkAccessKey:false,AVURLAssetAllowsConstrainedNetworkAccessKey:false
        ])
    }

    func open(_ next: URL, play: Bool) async {
        guard file != next || broken else { return }
        close()
        file = next
        let asset = Self.asset(next)
        let seconds = (try? await asset.load(.duration).seconds) ?? 0
        let plays = (try? await asset.load(.isPlayable)) ?? false
        guard file == next, !Task.isCancelled else { return }
        guard seconds.isFinite, seconds > 0, plays else { broken = true; return }
        length = seconds
        let made = AVPlayer(playerItem:AVPlayerItem(asset:asset))
        made.allowsExternalPlayback = false
        player = made
        if play { start() }
    }

    func start() {
        guard let player else { return }
        VoicePlayer.shared.pause()
        // A call keeps the sound for itself.
        let call = DirectCalls.shared.current.state != .idle
        player.isMuted = call
        if !call {
            sounded = true
            try? AVAudioSession.sharedInstance().setCategory(.playback,mode:.moviePlayback)
            try? AVAudioSession.sharedInstance().setActive(true)
        }
        if position >= length - 0.05 { seek(0) }
        player.play()
        playing = true
        follow?.cancel()
        follow = Task { [weak self] in
            while !Task.isCancelled {
                do { try await Task.sleep(for:.milliseconds(100)) } catch { return }
                guard let self, let player = self.player else { return }
                let now = player.currentTime().seconds
                if now.isFinite { self.position = min(now,self.length) }
                if player.timeControlStatus == .paused { self.playing = false; return }
            }
        }
    }

    func pause() {
        follow?.cancel()
        player?.pause()
        if playing { playing = false }
    }

    func toggle() { playing ? pause() : start() }

    func seek(_ time: Double) {
        position = time
        player?.seek(to:CMTime(seconds:time,preferredTimescale:600),toleranceBefore:.zero,toleranceAfter:.zero)
    }

    func close() {
        pause()
        player?.replaceCurrentItem(with:nil)
        player = nil
        file = nil
        broken = false
        position = 0
        length = 0
        if sounded, DirectCalls.shared.current.state == .idle {
            try? AVAudioSession.sharedInstance().setActive(false,options:.notifyOthersOnDeactivation)
        }
        sounded = false
    }
}

/// A video over the whole page: its first picture until it plays.
struct FilmPage: View {
    let file: URL
    /// Nil while another page is in sight.
    let film: FilmPlayer?
    var pull: ((CGFloat, CGFloat?) -> Void)?
    let tapped: () -> Void
    @State private var still: UIImage?

    var body: some View {
        ZStack {
            if film?.broken == true { Words("This video can’t be played here.").foregroundStyle(.white).padding(24) }
            else {
                if still == nil && film?.player == nil { ProgressView().tint(.white) }
                FilmSurface(player:film?.player,still:still,pull:pull,tapped:tapped)
            }
        }
        .frame(maxWidth:.infinity,maxHeight:.infinity)
        .task(id:file) { still = await SmallPicture.still(file,1280) }
        .onDisappear { still = nil }
    }
}

private struct FilmSurface: UIViewRepresentable {
    let player: AVPlayer?
    let still: UIImage?
    let pull: ((CGFloat, CGFloat?) -> Void)?
    let tapped: () -> Void

    func makeUIView(context: Context) -> Surface { Surface() }

    func updateUIView(_ view: Surface, context: Context) {
        view.tapped = tapped
        view.pull = pull
        view.poster.image = still
        if view.film.player !== player { view.film.player = player }
    }

    final class Surface: UIView, UIGestureRecognizerDelegate {
        override class var layerClass: AnyClass { AVPlayerLayer.self }
        var film: AVPlayerLayer { layer as! AVPlayerLayer }
        let poster = UIImageView()
        var tapped: (() -> Void)?
        var pull: ((CGFloat, CGFloat?) -> Void)?
        private var ready: NSKeyValueObservation?
        private lazy var pulling = UIPanGestureRecognizer(target:self,action:#selector(pulled(_:)))

        init() {
            super.init(frame:.zero)
            poster.contentMode = .scaleAspectFit
            poster.autoresizingMask = [.flexibleWidth,.flexibleHeight]
            addSubview(poster)
            addGestureRecognizer(UITapGestureRecognizer(target:self,action:#selector(tap)))
            pulling.delegate = self
            addGestureRecognizer(pulling)
            isAccessibilityElement = true
            accessibilityLabel = "Video"
            ready = film.observe(\.isReadyForDisplay,options:[.initial,.new]) { [weak self] layer, _ in
                let shown = layer.isReadyForDisplay
                DispatchQueue.main.async { self?.poster.isHidden = shown }
            }
        }
        required init?(coder: NSCoder) { nil }

        override func gestureRecognizerShouldBegin(_ gesture: UIGestureRecognizer) -> Bool {
            guard gesture === pulling else { return super.gestureRecognizerShouldBegin(gesture) }
            let way = pulling.velocity(in:window)
            return pull != nil && way.y > abs(way.x)
        }
        @objc private func tap() { tapped?() }
        @objc private func pulled(_ gesture: UIPanGestureRecognizer) {
            let way = max(0,gesture.translation(in:window).y)
            switch gesture.state {
            case .changed: pull?(way,nil)
            case .ended: pull?(way,gesture.velocity(in:window).y)
            case .cancelled, .failed: pull?(0,0)
            default: break
            }
        }
    }
}

/// Play and pause, in the middle over the video.
struct FilmButton: View {
    @ObservedObject var film: FilmPlayer
    var body: some View {
        Button { film.toggle() } label: {
            Image(systemName:film.playing ? "pause.fill" : "play.fill").shown().font(.system(size:30)).foregroundStyle(.white)
                .frame(width:68,height:68).background(.black.opacity(0.5),in:Circle()).contentShape(Circle())
        }.buttonStyle(.plain).accessibilityLabel(film.playing ? "Pause" : "Play")
    }
}

/// How far the video is, to be moved.
struct FilmBar: View {
    @ObservedObject var film: FilmPlayer
    var body: some View {
        HStack(spacing:10) {
            Text(verbatim:voiceTime(film.position)).shown()
            Slider(value:Binding(get:{ film.position },set:{ film.seek($0) }),in:0...max(0.001,film.length)).accessibilityLabel("Playback position")
            Text(verbatim:voiceTime(film.length)).shown()
        }.font(.footnote.monospacedDigit()).foregroundStyle(.white).padding(.horizontal,16)
    }
}
