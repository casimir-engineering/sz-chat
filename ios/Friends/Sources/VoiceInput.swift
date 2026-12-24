import AVFoundation
import Combine
import SwiftUI

/// What changes many times a second while recording. Only the views that show it follow it.
@MainActor final class VoiceMotion: ObservableObject {
    @Published var slide = CGSize.zero
    @Published var level = 0.0
    @Published var time = 0.0
    /// How much of a kept recording is used, from 0 to 1.
    @Published var part = 0.0...1.0
}

/// Recording a voice message in one chat: hold, slide left to cancel or up to go on without holding, then send,
/// or listen, cut and continue. Distances and times are Telegram's (TGModernConversationInputMicButton).
@MainActor final class VoiceInput: ObservableObject {
    enum Stage { case idle, held, locked, kept }
    @Published private(set) var stage = Stage.idle
    @Published private(set) var take: VoiceTake?
    /// A file is being put together.
    @Published private(set) var busy = false
    @Published private(set) var hint = false
    @Published var off = false
    @Published var asksToCut = false
    let motion = VoiceMotion()

    private let chat: String
    private var folder: URL?
    private var microphone: VoiceMicrophone?
    private var piece: URL?
    private var run = UUID()
    private var watch: Task<Void, Never>?
    private var hinting: Task<Void, Never>?
    private var events = Set<AnyCancellable>()
    private var core: Friends { .shared }

    init(_ chat: String) {
        self.chat = chat
        NotificationCenter.default.publisher(for:UIApplication.didEnterBackgroundNotification)
            .sink { [weak self] _ in self?.keep() }.store(in:&events)
        DirectCalls.shared.$current.sink { [weak self] in if $0.state != .idle { self?.keep() } }.store(in:&events)
    }

    var recording: Bool { stage == .held || stage == .locked }

    /// Shows what was left in this chat.
    func load(_ account: String) {
        let place = VoiceTake.folder(chat,account:account)
        guard place != folder else { return }
        keep()
        folder = place
        stage = .idle
        read()
    }

    private func read(cut: ClosedRange<Double>? = nil, then next: ((VoiceTake?) -> Void)? = nil) {
        guard let folder else { return }
        busy = true
        let known = cut == nil ? nil : take
        Task {
            let found = await Task.detached(priority:.userInitiated) {
                if let known, let cut { return known.cut(to:cut) }
                return VoiceTake.kept(in:folder)
            }.value
            guard folder == self.folder else { return }
            busy = false
            if let next { next(found); return }
            show(found)
        }
    }

    private func show(_ found: VoiceTake?) {
        take = found
        motion.part = 0...1
        stage = found == nil ? .idle : .kept
    }

    // MARK: The finger

    func press() {
        guard stage == .idle, !busy else { return }
        switch AVAudioApplication.shared.recordPermission {
        case .granted: record(.held)
        case .undetermined:
            Task { if await AVAudioApplication.requestRecordPermission() { explain() } }
        default: off = true
        }
    }

    /// For VoiceOver, where nothing can be held.
    func pressWithoutHolding() {
        press()
        if stage == .held { lock() }
    }

    func slide(_ way: CGSize) {
        guard stage == .held else { return }
        motion.slide = CGSize(width:min(0,way.width),height:min(0,way.height))
        if way.width <= -150 { cancel() } else if way.height <= -110 { lock() }
    }

    func release(_ way: CGSize, speed: CGSize) {
        guard stage == .held else { return }
        if abs(way.width) > abs(way.height) {
            if way.width < -100 || speed.width < -400 { cancel(); return }
        } else if way.height < -60 || speed.height < -400 { lock(); return }
        send()
    }

    func lock() {
        guard stage == .held else { return }
        motion.slide = .zero
        stage = .locked
    }

    func explain() {
        hint = true
        hinting?.cancel()
        hinting = Task {
            do { try await Task.sleep(for:.seconds(2.5)) } catch { return }
            hint = false
        }
    }

    // MARK: Recording

    private func record(_ next: Stage) {
        guard DirectCalls.shared.current.state == .idle else { core.notice = "You can record a voice message after this call."; return }
        let before = next == .locked ? take?.length ?? 0 : 0
        guard VoiceTake.longest - before > 1 else { core.notice = "This recording can’t get longer. Send it, then record another."; return }
        guard let folder, let url = try? VoiceTake.place(in:folder) else { core.notice = "Couldn’t start the microphone."; return }
        UIImpactFeedbackGenerator(style:.light).impactOccurred()
        VoicePlayer.shared.stop()
        let id = UUID()
        run = id
        piece = url
        hint = false
        motion.slide = .zero
        motion.level = 0
        motion.time = before
        stage = next
        UIApplication.shared.isIdleTimerDisabled = true
        watch = Task {
            let opened = await Task.detached(priority:.userInitiated) { try? VoiceMicrophone(url,longest:VoiceTake.longest - before) }.value
            guard run == id else {
                opened?.stop()
                try? FileManager.default.removeItem(at:url)
                return
            }
            guard let opened else {
                end()
                try? FileManager.default.removeItem(at:url)
                core.notice = "Couldn’t start the microphone."
                read()
                return
            }
            microphone = opened
            while !Task.isCancelled {
                guard opened.running else { keep(); return }
                motion.level = motion.level * 0.81 + opened.level * 0.19
                motion.time = before + opened.time
                do { try await Task.sleep(for:.milliseconds(33)) } catch { return }
            }
        }
    }

    private func end() {
        run = UUID()
        watch?.cancel()
        microphone?.stop()
        microphone = nil
        piece = nil
        UIApplication.shared.isIdleTimerDisabled = false
    }

    /// Ends the recording and leaves it in the message field. Never sends it.
    func keep() {
        guard recording else { return }
        let started = microphone != nil
        end()
        // Without a microphone yet there is only what was there before.
        if !started && take == nil { stage = .idle } else { read() }
    }

    /// Gives up the whole recording.
    func cancel() {
        guard recording else { return }
        end()
        clear()
    }

    func delete() {
        VoicePlayer.shared.stop()
        clear()
    }

    private func clear() {
        if let folder { try? FileManager.default.removeItem(at:folder) }
        show(nil)
    }

    func send() {
        guard !busy, stage != .idle else { return }
        let part = stage == .kept ? motion.part : 0...1
        if recording {
            let slip = motion.time < VoiceTake.shortest
            guard !slip else { cancel(); explain(); return }
            guard ready else { keep(); return }
            end()
            stage = .idle
            read { found in
                self.take = found
                self.deliver(part)
            }
        } else if ready {
            VoicePlayer.shared.stop()
            stage = .idle
            deliver(part)
        }
    }

    private var ready: Bool {
        if core.ready, core.chat.text("conversation_id") == chat, core.chat.object("composer").flag("enabled") { return true }
        core.notice = "This conversation is unavailable."
        return false
    }

    private func deliver(_ part: ClosedRange<Double>) {
        guard let take, let folder else { fail("Couldn’t keep this recording. Please try again."); return }
        busy = true
        Task {
            let media = await Task.detached(priority:.userInitiated) { take.message(part) }.value
            guard let media, let file = try? media.commit() else { fail("Couldn’t send this recording. Please try again."); return }
            core.sendFiles([["path":file.path,"display_name":file.lastPathComponent]],to:chat,token:media.id.uuidString,failure:{ error in
                self.fail(GroupChat.reason(error.text("code")) ?? error.text("message").nonempty ?? "Couldn’t send. Try again.")
            }) {
                try? FileManager.default.removeItem(at:folder)
                self.busy = false
                if self.folder == folder { self.show(nil) }
            }
        }
    }

    private func fail(_ text: String) {
        busy = false
        core.notice = text
        // It stays, to be sent again.
        stage = take == nil ? .idle : .kept
    }

    // MARK: The kept recording

    func listen() {
        guard let take else { return }
        let part = motion.part
        if !VoicePlayer.shared.toggle(Self.sound(chat),file:take.url,part:take.length * part.lowerBound...take.length * part.upperBound,normalSpeed:true),
           DirectCalls.shared.current.state == .idle { core.notice = "This recording can’t be played." }
    }

    static func sound(_ chat: String) -> String { "recorded\n" + chat }

    /// Records on at the end. A cut can't be taken back then, so the first time it asks.
    func goOn() {
        if motion.part == 0...1 { record(.locked) }
        else if UserDefaults.standard.bool(forKey:"voiceCutExplained") { cutAndGoOn() }
        else { asksToCut = true }
    }

    func cutAndGoOn() {
        UserDefaults.standard.set(true,forKey:"voiceCutExplained")
        VoicePlayer.shared.stop()
        read(cut:motion.part) { found in
            guard let found else { self.core.notice = "Couldn’t trim this recording. Please try again."; return }
            self.show(found)
            self.record(.locked)
        }
    }
}
