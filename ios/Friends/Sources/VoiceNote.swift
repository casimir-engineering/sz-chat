import SwiftUI
import AVFoundation

struct VoiceNote: View {
    let conversation: String
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var phase
    @ObservedObject private var phone = DirectCalls.shared
    @State private var pending: PendingMedia?
    @State private var recorder: AVAudioRecorder?
    @State private var player: AVAudioPlayer?
    @State private var seconds = 0.0
    @State private var playing = false
    @State private var error: String?
    @State private var requesting = false
    @State private var meter = [Double]()

    var body: some View {
        NavigationStack {
            VStack(spacing:18) {
                Spacer()
                if let error {
                    Text(error).multilineTextAlignment(.center)
                } else if requesting {
                    Words("Allow microphone access to record a voice message.")
                } else {
                    HStack(spacing:3) {
                        ForEach(0..<36, id:\.self) { index in
                            let level = index < meter.count ? meter[index] : 0
                            Capsule().fill(.tint).frame(width:4,height:4 + level * 52)
                        }
                    }.frame(height:56).accessibilityHidden(true)
                    Text(Duration.seconds(seconds).formatted(.time(pattern:.minuteSecond(padMinuteToLength:1))))
                        .font(.title.monospacedDigit())
                    if recorder != nil {
                        Button { stop() } label: {
                            Label("Stop recording", systemImage:"stop.circle.fill").shown().font(.headline)
                        }.tint(.red).buttonStyle(.borderedProminent)
                    } else if let player {
                        HStack(spacing:28) {
                            Button { dismiss() } label: { Image(systemName:"trash.fill").shown() }
                                .tint(.red).accessibilityLabel("Discard recording")
                            Button {
                                if player.isPlaying { player.pause() } else { player.play() }
                                playing = player.isPlaying
                            } label: { Image(systemName:playing ? "pause.circle.fill" : "play.circle.fill").shown().font(.largeTitle) }
                            .accessibilityLabel(playing ? "Pause recording" : "Play recording")
                            Button {
                                guard let pending else { return }
                                player.stop()
                                core.send([pending], to:conversation)
                                dismiss()
                            } label: { Image(systemName:"arrow.up.circle.fill").shown().font(.largeTitle) }
                            .accessibilityLabel("Send voice message")
                            .disabled(core.chat.text("conversation_id") != conversation)
                        }
                    }
                }
                Spacer()
            }
            .padding()
            .screen("Voice message",title:ScreenCover.own(recorder != nil ? "Recording…" : "Voice message"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement:.cancellationAction) { Button(words:"Cancel") { dismiss() } } }
        }
        .presentationDetents([.medium,.large])
        .overlay { if phase != .active { Color(uiColor:.systemBackground).ignoresSafeArea() } }
        .onChange(of:phase) { _, value in if value != .active { stop(); player?.pause() } }
        .onChange(of:phone.current.state) { _, state in if state != .idle { stop(); player?.pause() } }
        .onChange(of:core.ready) { _, ready in if !ready { dismiss() } }
        .onDisappear { stop(); player?.stop() }
        .task {
            requesting = true
            let granted = await AVAudioApplication.requestRecordPermission()
            requesting = false
            guard granted else {
                error = "Allow microphone access for SZ Chat in Settings to record voice messages."
                return
            }
            while phase == .inactive {
                do { try await Task.sleep(for:.milliseconds(80)) } catch { return }
            }
            guard !Task.isCancelled, phase == .active, phone.current.state == .idle else { dismiss(); return }
            start()
            while !Task.isCancelled {
                if let recorder {
                    if !recorder.isRecording { stop(); continue }
                    seconds = recorder.currentTime
                    recorder.updateMeters()
                    meter.append(max(0,min(1,Double(recorder.averagePower(forChannel:0) + 48) / 48)))
                    if meter.count > 36 { meter.removeFirst() }
                }
                if let player {
                    playing = player.isPlaying
                    seconds = max(0,player.duration-player.currentTime)
                }
                do { try await Task.sleep(for:.milliseconds(100)) } catch { return }
            }
        }
    }

    private func start() {
        let session = AVAudioSession.sharedInstance()
        do {
            let note = try PendingMedia(name:"Voice.m4a")
            try session.setCategory(.record, mode:.default)
            try session.setActive(true)
            let settings: [String:Any] = [AVFormatIDKey:kAudioFormatMPEG4AAC, AVSampleRateKey:24000,
                                        AVNumberOfChannelsKey:1, AVEncoderBitRateKey:64000]
            let input = try AVAudioRecorder(url:note.url, settings:settings)
            input.isMeteringEnabled = true
            guard input.record(forDuration:300) else { throw PendingMedia.Failure.unsupported }
            recorder = input
            pending = note
        } catch {
            try? session.setActive(false, options:.notifyOthersOnDeactivation)
            try? session.setCategory(.soloAmbient)
            self.error = "Recording isn’t available."
        }
    }

    private func stop() {
        guard let input = recorder else { return }
        recorder = nil
        input.stop()
        let session = AVAudioSession.sharedInstance()
        try? session.setActive(false, options:.notifyOthersOnDeactivation)
        try? session.setCategory(.soloAmbient)
        player = try? AVAudioPlayer(contentsOf:input.url)
        if (player?.duration ?? 0) < 0.2 { error = "Recording too short. Please try again." }
    }
}
