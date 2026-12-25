import AVFoundation
import SwiftUI

/// All helper events and lifecycle changes are serialized by the app's main queue.
/// An invite never authorizes microphone access. Consent is bound to both person and call.
final class DirectCalls: ObservableObject {
    static let shared = DirectCalls()
    private var core: Friends { Friends.shared }
    @Published private(set) var current = CallState() {
        didSet {
            if (oldValue.state == .idle) != (current.state == .idle) { core.reconcileRelay() }
        }
    }
    @Published private(set) var covered = true
    @Published private(set) var muted = false
    @Published private(set) var speaker = false
    @Published private(set) var outputs: [SoundOutput] = []
    @Published private(set) var output: SoundOutput?
    /// Placed as a video call. The camera starts once they have answered.
    private(set) var withCamera = false
    private var cameraDue = false
    private var loudDue = false
    /// How the call that is ending was settled on another of the person’s devices.
    private var settled = ""
    private var callChanged = false
    @Published private(set) var busy = false {
        didSet { if busy != oldValue { core.reconcileRelay() } }
    }
    @Published private(set) var since = Date()
    @Published var problem: String?
    private var enabled = false
    private var permissionPrompt = false
    private var afterPrompt: (() -> Void)?
    private var deadline: TimeInterval?
    private var token = UUID()
    private var authorized: (person:String, id:String, group:String, host:Bool)?
    private var audio: CallAudio?
    let video = CallVideo()
    private var panel: CallWindow?
    private var scheduled: DispatchWorkItem?
    private var watchdog: DispatchWorkItem?
    private lazy var system = CallSystem(self)
    private var observations: [NSObjectProtocol] = []
    private var background = false
    private var helperAwake: Bool?
    private var pushInvite: (id: String, account: PushAccount)? {
        didSet { if (pushInvite == nil) != (oldValue == nil) { core.reconcileRelay() } }
    }
    var idleForRelay: Bool { current.state == .idle && !busy && pushInvite == nil }
    private var pushPolling = false
    private var refreshingPush = false
    private var interrupted = false
    private var audioRecovery: DispatchWorkItem?
    private var audioRetries = 0
    private var audioCheck: TimeInterval = 0
    private var stalls = 0
    private var lastStall: TimeInterval = -.infinity
    private var callTask = UIBackgroundTaskIdentifier.invalid
    private var ringInBackground: Bool {
        UserDefaults.standard.object(forKey:"backgroundCallRinging") as? Bool ?? true
    }

    private init() {
        video.sharingChanged = { [weak self] sharing in self?.panel?.sharing = sharing }
        let events: [Notification.Name] = [
            AVAudioSession.interruptionNotification, AVAudioSession.routeChangeNotification,
            AVAudioSession.mediaServicesWereResetNotification, .AVAudioEngineConfigurationChange
        ]
        observations = events.map { name in
            NotificationCenter.default.addObserver(forName:name,object:nil,queue:.main) { [weak self] note in
                self?.audioEvent(note)
            }
        }
        observations.append(NotificationCenter.default.addObserver(
            forName:UIApplication.protectedDataWillBecomeUnavailableNotification,
            object:nil,queue:.main) { [weak self] _ in self?.video.stop() })
    }

    // A verified wake temporarily reconnects the helper. No permanent
    // background task or unapproved capture is used for keepalive.
    func lifecycle(_ phase: ScenePhase) {
        covered = phase != .active
        if covered && video.viewing { video.resetView() }
        if phase != .inactive { background = phase == .background }
        if background && (!video.entireScreen || !UIApplication.shared.isProtectedDataAvailable) { video.stop() }
        updateReachability()
        let canPoll = CallPolicy.poll(ready:core.ready,supported:core.supportsCalls,background:background,
                                      ring:ringInBackground,hasCall:current.state != .idle)
        guard canPoll else {
            if enabled { enabled = false; end() }
            return
        }
        if !covered, enabled, let action = afterPrompt {
            afterPrompt = nil
            permissionPrompt = false
            action()
        }
        if !enabled {
            enabled = true
            schedule(0)
        } else if phase == .active && !busy && current.state == .idle {
            schedule(0)
        }
        if current.state == .active && !system.managed && background { stopAudio() }
        if phase == .active { ensureAudio() }
    }

    private func updateReachability() {
        let awake = !background || current.state != .idle || pushInvite != nil || refreshingPush
        guard helperAwake != awake else { return }
        helperAwake = awake
        friends_foreground(awake)
    }

    func pushRefresh(active: Bool) {
        refreshingPush = active
        updateReachability()
    }

    func receivePushCall(id: String?, account: PushAccount?, fresh: Bool, mustReport: Bool, completion: @escaping () -> Void) {
        var eligibleID: String?
        if let id, let account, ringInBackground {
            if let local = core.pushAccount {
                if local == account { eligibleID = id }
            } else { eligibleID = id }
        }
        guard system.reportWake(id: eligibleID, fresh: fresh, required: mustReport, completion: completion),
              let id = eligibleID, let account else { return }
        pushInvite = (id, account)
        updateReachability()
        pushBindingChanged()
        // The caller keeps trying for 30 seconds.
        DispatchQueue.main.asyncAfter(deadline: .now() + 30) { [weak self] in self?.finishPushCall(id) }
    }

    func pushBindingChanged() {
        guard let wake = pushInvite, core.ready, let local = core.pushAccount else { return }
        guard local == wake.account, core.supportsPushWake, core.supportsCalls else { finishPushCall(wake.id); return }
        guard !pushPolling else { return }
        pushPolling = true
        // A cold start may have sent foreground before the embedded helper existed.
        friends_foreground(true)
        if !enabled { enabled = true }
        if !busy && current.state == .idle { schedule(0) }
    }

    func finishPushCall(_ id: String) {
        guard pushInvite?.id == id else { return }
        pushInvite = nil
        pushPolling = false
        system.abandonWake(id)
        updateReachability()
    }

    private func finishTask() {
        guard callTask != .invalid else { return }
        UIApplication.shared.endBackgroundTask(callTask)
        callTask = .invalid
    }

    private func beginRingingTask() {
        guard callTask == .invalid else { return }
        callTask = UIApplication.shared.beginBackgroundTask(withName:"Answer call") { [weak self] in
            self?.finishTask()
        }
    }

    private func stopAudio() {
        audioRecovery?.cancel()
        audioRecovery = nil
        let old = audio
        audio = nil
        old?.stop()
    }

    func audioActivation(_ active: Bool) {
        interrupted = !active
        if !active && (video.entireScreen || video.pickingBroadcast) { video.stop() }
        if active { ensureAudio() } else { stopAudio() }
    }

    private func audioEvent(_ note: Notification) {
        guard current.state == .active else { return }
        switch note.name {
        case AVAudioSession.interruptionNotification:
            guard let type = note.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt else { return }
            audioActivation(type == AVAudioSession.InterruptionType.ended.rawValue)
        case AVAudioSession.routeChangeNotification:
            soundChanged()
            guard let reason = note.userInfo?[AVAudioSessionRouteChangeReasonKey] as? UInt,
                  let change = AVAudioSession.RouteChangeReason(rawValue:reason),
                  change == .oldDeviceUnavailable || change == .newDeviceAvailable else { return }
            restartAudio()
        case AVAudioSession.mediaServicesWereResetNotification:
            restartAudio()
        default:
            if let audio, audio.owns(note.object), !audio.running { restartAudio() }
        }
    }

    private func restartAudio() {
        stopAudio()
        let id = current.id
        let work = DispatchWorkItem { [weak self] in
            guard let self, self.current.id == id else { return }
            self.audioRecovery = nil
            self.ensureAudio()
        }
        audioRecovery = work
        DispatchQueue.main.asyncAfter(deadline:.now() + 0.15,execute:work)
    }

    private func ensureAudio() {
        guard audioRecovery == nil, current.state == .active, current.allowed,
              authorized?.id == current.id else { return }
        let now = ProcessInfo.processInfo.systemUptime
        if let audio {
            guard now >= audioCheck, !interrupted, !current.reconnecting else { return }
            audioCheck = now + 0.5
            // A failed route switch can leave a running engine with no tap
            // callbacks. Attempt clean sessions, then use plain input once.
            if now - lastStall > 20 { stalls = 0 }
            guard !audio.running || (!muted && audio.monitor.stalled(at:now)) else { return }
            lastStall = now
            stalls += 1
            guard stalls <= 3 else {
                end()
                core.notice = "The microphone stopped responding. Try calling again."
                return
            }
            restartAudio()
            return
        }
        let granted = AVAudioApplication.shared.recordPermission == .granted
        guard granted else { end(); return }
        guard CallPolicy.capture(active:true,allowed:current.allowed,granted:granted,managed:system.managed,
                                 activated:system.activated,covered:covered,interrupted:interrupted) else { return }
        let stream = CallAudio()
        do {
            try stream.start(managed:system.managed,processing:audioRetries < 2 && stalls < 3,
                             muted:muted || current.reconnecting)
            audio = stream
            audioCheck = now + 2.5
            audioRetries = 0
            finishTask()
            soundChanged()
            if loudDue {
                loudDue = false
                // In a video call the phone is held in front of the face.
                if output?.kind == .phone, let loud = outputs.last { choose(loud) }
            }
        } catch {
            stream.stop()
            audioRetries += 1
            if audioRetries < 4 { restartAudio() }
            else {
                end()
                core.notice = "Audio isn’t available for this call."
            }
        }
    }

    private func invalidate() {
        token = UUID()
        scheduled?.cancel()
        watchdog?.cancel()
        scheduled = nil
        watchdog = nil
    }

    /// A call came in, or changed, while nobody was asking.
    func changed() {
        callChanged = true
        // An answer on its way asks again by itself.
        if watchdog == nil, !busy, current.state == .idle { schedule(0) }
    }

    private func schedule(_ seconds: TimeInterval) {
        guard enabled else { return }
        scheduled?.cancel()
        let next = DispatchWorkItem { [weak self] in self?.poll() }
        scheduled = next
        DispatchQueue.main.asyncAfter(deadline:.now() + seconds, execute:next)
    }

    private var canShowVideo: Bool {
        !covered && UIApplication.shared.isProtectedDataAvailable && panel?.windowScene?.activationState == .foregroundActive
    }

    private func poll() {
        guard enabled && core.ready && !busy else { return }
        if background && current.state == .idle && !ringInBackground { return }
        var fields = JSON()
        if current.state == .idle { fields["events"] = true } else { fields["call_id"] = current.id }
        callChanged = false
        if current.state == .active && current.allowed && !current.reconnecting && !muted, let frame = audio?.frames.take() {
            fields["audio"] = frame
        }
        if (video.entireScreen || video.pickingBroadcast) &&
            (current.state != .active || !current.allowed || current.reconnecting || !current.canPublish ||
             audio == nil || !UIApplication.shared.isProtectedDataAvailable) { video.stop() }
        if current.state == .active && current.allowed && audio != nil {
            if video.entireScreen && covered {
                video.capabilities(&fields,sending:true,receiving:false)
                video.poll(&fields,callID:current.id)
            } else if background {
                video.suspend(&fields)
            } else {
                video.capabilities(&fields,sending:current.canPublish,receiving:current.canReceive)
                if canShowVideo && !current.reconnecting { video.poll(&fields, callID:current.id) }
            }
        }
        send("call_poll", fields)
    }

    private func send(_ intent: String, _ fields: JSON) {
        invalidate()
        let generation = token
        let start = ProcessInfo.processInfo.systemUptime
        let timeout = DispatchWorkItem { [weak self] in
            guard let self, self.token == generation else { return }
            self.end()
        }
        watchdog = timeout
        DispatchQueue.main.asyncAfter(deadline:.now() + 5, execute:timeout)
        core.call(intent, fields, failure:{ [weak self] _ in
            guard let self, self.token == generation else { return }
            self.end()
            if intent == "call_accept" { self.core.notice = "Couldn’t answer the call. Try calling back." }
            else if fields["group_id"] != nil { self.core.notice = "Couldn’t start the group call. Try again." }
            else if intent == "call_start" { self.core.notice = "Couldn’t start the call. Ask your friend to open SZ Chat, then try again." }
        }, done:{ [weak self] result in
            guard let self else { return }
            let next = CallState(result)
            guard self.token == generation && self.enabled else {
                if intent != "call_poll" && next.state != .idle { self.release(next.id) }
                return
            }
            self.watchdog?.cancel()
            self.watchdog = nil
            if self.busy { self.busy = false }
            let requested = fields.text("group_id")
            if intent == "call_start", next.group == requested, next.host == !requested.isEmpty,
               next.conversation == (requested.isEmpty ? fields.text("conversation_id") : requested),
               next.state == .outgoing || next.state == .active {
                self.authorized = (next.conversation,next.id,next.group,next.host)
            }
            self.update(next, frames:result["audio"] as? [String] ?? [], reason:result.text("reason"))
            if self.current.state == .active && self.current.allowed && self.audio != nil && self.canShowVideo {
                self.video.receive(result,callID:self.current.id,sending:self.current.canPublish,
                                   receiving:self.current.canReceive)
                // Later than this it would come as a surprise. The button for it is there.
                if self.cameraDue && Date().timeIntervalSince(self.since) > 10 { self.cameraDue = false }
                if self.cameraDue && self.video.canShare && !self.video.asking {
                    self.cameraDue = false
                    self.video.startCamera()
                }
                if self.video.local != .off || self.video.remote != .off { CallHistory.shared.pictures(self.current.id) }
            } else if self.video.entireScreen {
                self.video.broadcastFeedback(result,callID:self.current.id)
            }
            // The library says when a call comes in, so there is nothing to ask until then.
            if intent == "call_poll", result.flag("events"), self.current.state == .idle,
               self.pushInvite == nil, self.authorized == nil, !self.callChanged {
                self.deadline = nil
                return
            }
            let now = ProcessInfo.processInfo.systemUptime
            let interval = self.callChanged ? 0 : self.current.interval
            // Keep a steady sample clock across scheduler jitter. Never burst to catch up.
            let target = max((self.deadline ?? start) + interval, start + interval * 0.5)
            self.deadline = self.current.state == .active ? max(now,target) : nil
            self.schedule(max(0, (self.deadline ?? (start + interval)) - now))
        })
    }

    private func update(_ next: CallState, frames: [String], reason: String) {
        if next.state == .idle {
            let unreachable = current.connecting
            let outdated = current.state == .outgoing && reason == "needs_update"
            let name = current.name.nonempty ?? "This person"
            if current.state == .incoming, ["answered_elsewhere","declined_elsewhere"].contains(reason) {
                settled = reason
                CallHistory.shared.elsewhere(current.id,taken:reason == "answered_elsewhere")
            }
            if current.state != .idle || authorized != nil { clear() }
            if outdated { core.notice = "\(name) needs a newer version of SZ Chat to take this call." }
            else if unreachable { core.notice = "Couldn’t connect. Ask your friend to open SZ Chat, then try again." }
            return
        }
        if next.state == .incoming && system.wasDeclined(next.id) {
            CallHistory.shared.began(next)
            CallHistory.shared.declined(next.id)
            finishPushCall(next.id)
            release(next.id)
            clear()
            return
        }
        if let wake = pushInvite, next.state == .incoming {
            guard let account = core.pushAccount else { return }
            if next.id != wake.id || account != wake.account || next.conference || !next.allowed {
                finishPushCall(wake.id)
            }
        }
        guard next.canFollow(current), (!next.conference || core.supportsGroupCalls),
              (!next.conferenceMedia || core.supportsGroupMedia), !(next.host && next.state == .incoming) else {
            release(next.id)
            clear()
            return
        }
        if next.state != .incoming {
            guard authorized?.person == next.conversation, authorized?.id == next.id,
                  authorized?.group == next.group, authorized?.host == next.host,
                  next.state != .active || next.allowed else {
                release(next.id)
                clear()
                return
            }
        } else if current.id != next.id {
            clear()
        }
        if current.reconnecting != next.reconnecting || current.continuing != next.continuing {
            audio?.frames.mute(muted || next.reconnecting)
            video.resetView()
        }
        let first = current.state == .idle
        if next.state == .incoming && (!next.allowed || (first && background && !ringInBackground)) {
            release(next.id)
            clear()
            return
        }
        let answered = next.state == .active && current.state != .active
        if answered { since = Date() }
        if current != next { current = next }
        if first { CallHistory.shared.began(next,video:withCamera) }
        if answered { CallHistory.shared.answered(next) }
        if first {
            updateReachability()
            if next.state == .incoming { beginRingingTask() }
            system.register(next)
            if pushInvite?.id == next.id { finishPushCall(next.id) }
        }
        if panel == nil, let scene = UIApplication.shared.connectedScenes.compactMap({ $0 as? UIWindowScene })
            .first(where: { $0.activationState == .foregroundActive }) {
            let window = CallWindow(windowScene:scene)
            scene.windows.forEach { $0.endEditing(true) }
            window.windowLevel = .normal + 1
            window.accessibilityViewIsModal = true
            window.rootViewController = UIHostingController(rootView:CallPanel(phone:self, video:video))
            window.rootViewController?.view.backgroundColor = .clear
            window.backgroundColor = .clear
            window.alpha = UIAccessibility.isReduceMotionEnabled ? 1 : 0
            window.isHidden = false
            if window.alpha == 0 { UIView.animate(withDuration:0.2) { window.alpha = 1 } }
            panel = window
        }
        guard next.state == .active else { return }
        system.active()
        ensureAudio()
        if !next.reconnecting { audio?.receive(frames) }
    }

    func start(_ conversation: String, video: Bool = false) {
        guard enabled, !busy, current.state == .idle,
              core.list.rows("rows").contains(where: { $0.text("conversation_id") == conversation && ChatState.canForward($0, from:"") })
        else { return }
        withCamera = video
        cameraDue = video
        loudDue = video
        permission { [weak self] in self?.send("call_start", ["conversation_id":conversation]) }
    }

    func startGroup(_ id: String) {
        guard current.state == .idle, core.supportsGroupCalls, GroupChat.canHost(core.chat,id:id),
              let group = GroupChat.rawID(id) else { return }
        withCamera = false
        cameraDue = false
        loudDue = false
        permission { [weak self] in
            guard let self else { return }
            guard self.core.supportsGroupCalls && GroupChat.canHost(self.core.chat,id:id) else { self.end(); return }
            self.send("call_start",["group_id":group])
        }
    }

    func accept() {
        if system.managed { system.answer() } else { answerFromSystem() }
    }

    func answerFromSystem() {
        let invite = current
        guard invite.state == .incoming else { return }
        permission { [weak self] in
            guard let self else { return }
            self.authorized = (invite.conversation,invite.id,invite.group,invite.host)
            self.send("call_accept", ["call_id":invite.id])
        }
    }

    private func permission(_ action: @escaping () -> Void) {
        guard enabled && !busy else { return }
        invalidate()
        busy = true
        let generation = token
        let status = AVAudioApplication.shared.recordPermission
        if status == .granted { action(); return }
        if background {
            end()
            core.notice = status == .undetermined
                ? "The call wasn’t answered because SZ Chat isn’t allowed to use the microphone yet. Answer your next call with SZ Chat open, then tap Allow."
                : "The call wasn’t answered because the microphone is off for SZ Chat. Turn it on in iPhone Settings → Privacy & Security → Microphone."
            return
        }
        permissionPrompt = status == .undetermined
        if permissionPrompt && current.state == .incoming { keepInvite(generation) }
        AVAudioApplication.requestRecordPermission { [weak self] granted in
            DispatchQueue.main.async {
                guard let self, self.enabled && self.token == generation else { return }
                guard granted else {
                    self.permissionPrompt = false
                    let message = "To make or answer calls, turn on SZ Chat in iPhone Settings → Privacy & Security → Microphone."
                    self.end()
                    self.core.notice = message
                    return
                }
                if self.covered {
                    self.afterPrompt = action
                } else {
                    self.permissionPrompt = false
                    action()
                }
            }
        }
    }

    // The helper expires an unpolled call after three seconds. While iOS displays the
    // permission sheet, refresh just this pending invite without opening an audio session.
    private func keepInvite(_ generation: UUID) {
        DispatchQueue.main.asyncAfter(deadline:.now()+0.5) { [weak self] in
            guard let self, self.enabled, self.core.ready, self.permissionPrompt, self.token == generation,
                  self.current.state == .incoming else { return }
            self.core.call("call_poll", ["call_id":self.current.id], failure:{ [weak self] _ in
                if self?.token == generation { self?.end() }
            }, done:{ [weak self] value in
                guard let self, self.token == generation else { return }
                let answer = CallState(value)
                guard answer.canFollow(self.current), !answer.host, answer.state == .incoming else { self.end(); return }
                self.keepInvite(generation)
            })
        }
    }

    func mute() {
        applyMute(!muted)
        system.mute(muted)
    }

    func applyMute(_ value: Bool) {
        muted = value
        audio?.frames.mute(muted || current.reconnecting)
    }

    func toggleSpeaker() {
        do {
            try AVAudioSession.sharedInstance().overrideOutputAudioPort(speaker ? .none : .speaker)
            speaker.toggle()
        } catch { problem = "The selected audio output is unavailable." }
    }

    func choose(_ next: SoundOutput) {
        do { try next.use() } catch { problem = "The selected audio output is unavailable." }
        soundChanged()
    }

    private func soundChanged() {
        outputs = SoundOutput.all()
        output = SoundOutput.current()
        speaker = output?.kind == .speaker
    }

    /// - Parameter unanswered: it rang, and ends here without the person having done anything. An older library calls that declined.
    private func release(_ id: String, unanswered: Bool = false) {
        guard core.ready && !id.isEmpty else { return }
        core.call("call_end", unanswered ? ["call_id":id,"unanswered":true] : ["call_id":id], failure:{ _ in }, done:nil)
    }

    /// The person ends or declines it.
    func hangUp() {
        if current.state == .incoming { CallHistory.shared.declined(current.id) }
        end(byPerson:true)
    }

    func end(byPerson: Bool = false) {
        invalidate()
        let id = current.id
        // Whoever tapped Answer has seen the call.
        let unanswered = !byPerson && current.state == .incoming && !busy && authorized?.id != id
        clear(local:true)
        release(id,unanswered:unanswered)
        schedule(0.8)
    }

    private func clear(local: Bool = false) {
        system.finish(local:local,reason:settled == "answered_elsewhere" ? .answeredElsewhere : settled == "declined_elsewhere" ? .declinedElsewhere
                      : current.state == .incoming ? .unanswered : .remoteEnded)
        settled = ""
        if current.state != .idle { CallHistory.shared.ended(current,since:since,answering:busy || authorized?.id == current.id) }
        finishTask()
        video.clear()
        stopAudio()
        interrupted = false
        audioRetries = 0
        stalls = 0
        lastStall = -.infinity
        panel?.isHidden = true
        panel = nil
        authorized = nil
        deadline = nil
        afterPrompt = nil
        permissionPrompt = false
        current = CallState()
        updateReachability()
        muted = false
        speaker = false
        outputs = []
        output = nil
        withCamera = false
        cameraDue = false
        loudDue = false
        busy = false
        problem = nil
    }
}

private struct CallPanel: View {
    @ObservedObject var phone: DirectCalls
    @ObservedObject var video: CallVideo
    @State private var handoffWarning = false
    @State private var clean = false
    @Environment(\.accessibilityReduceMotion) private var reduced

    var body: some View {
        Group {
            if video.local == .screen { ScreenBar(phone:phone,video:video) }
            else if clean && video.viewing && phone.current.state == .active {
                ZStack {
                    Color.black.ignoresSafeArea()
                    VideoStage(video:video,clean:true)
                        .allowsHitTesting(false).accessibilityHidden(true)
                    Button { clean = false } label: {
                        Color.clear.contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Show call controls")
                }
            } else { conversation }
        }
        .onChange(of:video.viewing) { _, viewing in if !viewing { clean = false } }
        .task(id:phone.current.needsContinuityHint) {
            handoffWarning = false
            guard phone.current.needsContinuityHint else { return }
            do { try await Task.sleep(for:.seconds(2.5)) } catch { return }
            if !Task.isCancelled { handoffWarning = true }
        }
        .overlay { if phone.covered { Color.black.ignoresSafeArea() } }
        .screenMark("Call")
    }

    private var conversation: some View {
        let call = phone.current
        let stage = video.local == .camera || video.viewing
        return ZStack {
            CallBackground(active:call.state == .active,lost:call.reconnecting)
            VStack(spacing:stage ? 10 : 16) {
                if !stage {
                    Spacer()
                    CallPicture(row:picture,waiting:call.state != .active)
                }
                if stage {
                    HStack(spacing:8) {
                        Image(systemName:call.conference ? "person.3.fill" : "lock.fill").shown()
                        Text(name:call.name).font(.headline).lineLimit(1)
                        Spacer(minLength:0)
                        if call.conference {
                            Text("\(call.participants) in call").shown().font(.caption)
                        }
                        Text(phone.since,style:.timer).shown().monospacedDigit().font(.subheadline)
                            .fixedSize(horizontal:true,vertical:false)
                        if video.viewing {
                            Button { clean = true } label: {
                                Image(systemName:"arrow.up.left.and.arrow.down.right").shown().frame(width:44,height:44)
                            }
                            .accessibilityLabel("Hide call controls")
                            .accessibilityHint("Tap the video to bring them back")
                        }
                    }
                    if call.reconnecting { Text("Reconnecting…").shown().font(.caption.bold()) }
                    else if call.needsContinuityHint && handoffWarning {
                        Text("Some people may disconnect if you leave.").shown().font(.caption)
                    } else if call.continuing { Text("Host left · Call continues").shown().font(.caption) }
                } else {
                    Text(name:call.name).font(.title).lineLimit(2)
                    if call.state == .active { Text(phone.since, style:.timer).shown().monospacedDigit() }
                    else { Text(call.state == .incoming ? "Incoming call" : call.connecting ? "Connecting…" : "Calling…").shown() }
                }
                if call.conference && !stage {
                    if call.reconnecting {
                        Label("Reconnecting…",systemImage:"arrow.triangle.2.circlepath").shown().font(.subheadline.bold())
                    } else {
                        Label(call.host ? "Group call · You’re hosting" : "Group call",systemImage:"person.3.fill").shown()
                            .font(.subheadline.bold())
                    }
                    if call.state == .active {
                        Text("\(call.participants) in call" + (call.continuing ? " · Host left" : "")).shown().font(.caption)
                        if call.needsContinuityHint && handoffWarning {
                            Text("Some people may disconnect if you leave.").shown().font(.caption)
                                .foregroundStyle(.white.opacity(0.8)).transition(.opacity)
                        }
                    } else if !call.host {
                        let name = call.hostName.isEmpty ? "The host" : call.hostName
                        Text(verbatim:name + (call.conferenceMedia
                            ? " mixes voices. Anyone can share video. Members may connect directly if the host leaves."
                            : " mixes voices. Only the host can share video."))
                            .font(.footnote).fixedSize(horizontal:false,vertical:true)
                    }
                } else if !stage { Label(phone.withCamera ? "Video call" : "Voice call", systemImage:"lock.fill").shown().font(.subheadline) }
                if !stage && !call.conference && call.state == .active {
                    if call.reconnecting { Label("Reconnecting…",systemImage:"arrow.triangle.2.circlepath").shown().font(.subheadline.bold()) }
                    else if !call.way.isEmpty { Text(call.way).shown().font(.subheadline).foregroundStyle(.white.opacity(0.86)) }
                }
                if let problem = phone.problem { Text(problem) }
                if stage { VideoStage(video:video) } else { Spacer() }
                if call.state == .active { VideoControls(video:video,name:call.name,canPublish:call.canPublish,conference:call.conference).dynamicTypeSize(...DynamicTypeSize.xxLarge) }
                HStack(alignment:.top, spacing:call.state == .active ? 24 : 72) {
                    if call.state == .active {
                        control(phone.muted ? "Unmute" : "Mute", symbol:phone.muted ? "mic.slash.fill" : "mic.fill",
                                chosen:phone.muted, action:phone.mute)
                    }
                    control(call.state == .incoming ? "Decline" : call.conference && (call.conferenceMedia || !call.host) ? "Leave" : "End", symbol:"phone.down.fill", color:Color(uiColor:UIColor(rgb:0xFF3B30)), action:phone.hangUp)
                    if call.state == .incoming {
                        control("Answer", symbol:"phone.fill", color:Color(uiColor:UIColor(rgb:0x34C759)), action:phone.accept).disabled(phone.busy)
                    } else if call.state == .active {
                        SoundButton(phone:phone)
                    }
                }
                .padding(.bottom,stage ? 4 : 26)
            }
            .padding().multilineTextAlignment(.center).foregroundStyle(.white)
        }
        // The page doesn’t scroll, and its buttons must always be there.
        .dynamicTypeSize(...DynamicTypeSize.accessibility1)
        .animation(reduced ? nil : .spring(response:0.3, dampingFraction:0.94), value:call.state)
    }

    /// The chat of the call. For one that isn’t in the list, the first letters of the name stand in.
    private var picture: JSON {
        let call = phone.current, core = Friends.shared
        let id = call.conference ? "group:" + call.group : call.conversation
        return (call.conference ? core.groupRows : core.chatRows).first { $0.text("conversation_id") == id }
            ?? ["title":call.name,"group":call.conference]
    }

    private func control(_ title: String, symbol: String, color: Color = .white.opacity(0.2), chosen: Bool = false, action: @escaping () -> Void) -> some View {
        Button(action:action) { CallFace(title:title,symbol:symbol,color:color,chosen:chosen) }
            .buttonStyle(.plain)
            .accessibilityLabel(title)
    }
}
