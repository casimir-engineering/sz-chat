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
    private var clock: DispatchSourceTimer?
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
    /// The person left the app, and what they sent is still going out.
    var leaving = false { didSet { updateReachability() } }
    /// The connection is interrupted and nothing has been heard since: the tone runs, also after the sound had to start anew.
    private var toneDue = false
    private var interrupted = false
    private var interruptedSince: TimeInterval = 0
    private var audioRecovery: DispatchWorkItem?
    private var audioCheck: TimeInterval = 0
    /// Which way of starting the sound this call is at, and how often iOS stopped it soon after.
    private var soundWay = CallAudio.Way.first
    private var resumes = 0
    private var soundSince: TimeInterval = 0
    /// How often the sound didn’t start since it last ran, and since when.
    private var failures = 0
    private var failing: TimeInterval? { didSet { if failing == nil { failingListen = nil } } }
    /// The same for listening only.
    private var failingListen: TimeInterval?
    /// Nothing brings the microphone back: only the friend is heard, and it is tried again now and then.
    private var microphoneLost = false
    private var microphonePause: TimeInterval = 10
    /// Since when a running call waits for iOS to hand the sound over, and the next own attempt.
    private var soundless: TimeInterval?
    private var ownSound: TimeInterval = 0
    /// iOS never handed this call's sound over, SZ Chat started it. A new start has nothing to wait for.
    private var runsOwnSound = false
    /// Opening the microphone can take long or never come back. On the main queue the whole call would stand still.
    private var soundQueue = DispatchQueue(label:"app.shenzhen.messenger.call-sound",qos:.userInteractive)
    private var starting: (sound: CallAudio, since: TimeInterval)?
    private var callTask = UIBackgroundTaskIdentifier.invalid
    private var ringInBackground: Bool {
        UserDefaults.standard.object(forKey:"backgroundCallRinging") as? Bool ?? true
    }

    private init() {
        // Woken by a call, the app has no window that would tell.
        background = UIApplication.shared.applicationState == .background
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
        if phase == .active {
            // iOS doesn’t always say when an interruption is over.
            interrupted = false
            ensureAudio()
        }
    }

    private func updateReachability() {
        let awake = !background || current.state != .idle || pushInvite != nil || refreshingPush || leaving
        guard helperAwake != awake else { return }
        helperAwake = awake
        friends_foreground(awake)
    }

    /// Whether something about notifications still needs the service while the app is in the background.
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
        // Until sound runs, nothing else keeps the app awake.
        beginRingingTask()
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
        if current.state == .idle { finishTask() }
        updateReachability()
    }

    /// - Parameter expired: iOS gives no more time, so nothing new begins.
    private func finishTask(expired: Bool = false) {
        guard callTask != .invalid else { return }
        // It goes on from there, during the call and after it.
        if !expired { Leaving.shared.left() }
        UIApplication.shared.endBackgroundTask(callTask)
        callTask = .invalid
    }

    private func beginRingingTask() {
        guard callTask == .invalid else { return }
        callTask = UIApplication.shared.beginBackgroundTask(withName:"Answer call") { [weak self] in
            self?.finishTask(expired: true)
        }
    }

    /// - Parameter ending: the call is over. The next one must not wait behind a start that may never come back.
    private func stopAudio(ending: Bool = false) {
        audioRecovery?.cancel()
        audioRecovery = nil
        guard let old = audio ?? starting?.sound else { return }
        let leaves = starting.map { ending || ProcessInfo.processInfo.systemUptime - $0.since > 3 } ?? false
        audio = nil
        starting = nil
        old.frames.mute(true)
        // What iOS has handed over, it takes back itself.
        let deactivates = !system.activated
        guard leaves else { soundQueue.async { old.stop(session:deactivates) }; return }
        // It closes behind its own start, whenever that comes back, and leaves the sound of a later call alone.
        soundQueue.async { [weak self] in
            old.stop(session:false)
            DispatchQueue.main.async {
                guard let self, self.idleForRelay, self.audio == nil, self.starting == nil, !self.system.activated else { return }
                self.soundQueue.async { old.stop() }
            }
        }
        soundQueue = DispatchQueue(label:"app.shenzhen.messenger.call-sound",qos:.userInteractive)
    }

    func audioActivation(_ active: Bool, interrupts: Bool = true) {
        if active {
            interrupted = false
            if system.activated { runsOwnSound = false }
        } else if interrupts && current.state == .active && (audio != nil || starting != nil || audioRecovery != nil) {
            interrupted = true
            interruptedSince = ProcessInfo.processInfo.systemUptime
        }
        if !active && (video.entireScreen || video.pickingBroadcast) { video.stop() }
        failures = 0
        failing = nil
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
            CallLog.add(change == .newDeviceAvailable ? "Another sound device is there" : "The sound device is gone")
            if microphoneLost {
                soundWay = .plain
                restartAudio(after:0.3)
            } else if audio != nil { resumeAudio() }
            // A start is still running or due: started() looks whether it came through.
        case AVAudioSession.mediaServicesWereResetNotification:
            CallLog.add("iOS restarted its sound")
            restartAudio()
        default:
            if let audio, audio.owns(note.object), !audio.running { soundStopped(audio) }
        }
    }

    /// iOS stops the engine when the hardware’s format changes, often just after the start.
    private func soundStopped(_ audio: CallAudio) {
        // Already waiting for iOS to be quiet.
        guard audioRecovery == nil else { resumeAudio(); return }
        let ran = ProcessInfo.processInfo.systemUptime - soundSince
        if ran > 5 { resumes = 0 }
        resumes += 1
        CallLog.add(String(format:"iOS stopped the sound after %.1f s, ",ran) + audio.words)
        if resumes > 2 {
            nextWay()
            restartAudio(after:audio.way == .listen ? 5 : 0.6)
        } else { resumeAudio() }
    }

    /// The same engine goes on, once nothing has changed for a moment.
    private func resumeAudio() {
        audioRecovery?.cancel()
        let id = current.id
        let work = DispatchWorkItem { [weak self] in
            guard let self, self.current.id == id else { return }
            self.audioRecovery = nil
            guard let stream = self.audio, !self.interrupted else { return }
            self.audio = nil
            stream.startsAnew()
            self.starting = (stream,ProcessInfo.processInfo.systemUptime)
            let quiet = self.muted || self.current.reconnecting
            self.soundQueue.async { [weak self] in
                let result = Result { try stream.resume(muted:quiet) }
                DispatchQueue.main.async { self?.started(stream,result,own:false) }
            }
        }
        audioRecovery = work
        DispatchQueue.main.asyncAfter(deadline:.now() + 0.3,execute:work)
    }

    private func nextWay() {
        resumes = 0
        soundWay = CallAudio.Way(rawValue:soundWay.rawValue + 1) ?? .listen
    }

    private static let unheard = "The microphone isn’t working right now, so you can’t be heard. SZ Chat keeps trying."

    private func restartAudio(after wait: TimeInterval = 0.15) {
        stopAudio()
        let id = current.id
        let work = DispatchWorkItem { [weak self] in
            guard let self, self.current.id == id else { return }
            self.audioRecovery = nil
            self.ensureAudio()
        }
        audioRecovery = work
        DispatchQueue.main.asyncAfter(deadline:.now() + wait,execute:work)
    }

    private static let silent = "The sound didn’t start. Try calling again."
    /// Why the other side or the connection ended a running call.
    private static let endings = ["connection_lost":"The connection was lost. Try calling again.",
                                  "no_sound":"The sound didn’t start on the other side. Try calling again."]

    /// iOS hands the sound over right after Answer, but not always. An app that takes it itself can get in the way of
    /// iOS, so that is the last step. Nobody may sit in a silent call.
    private func startsOwnSound(_ now: TimeInterval) -> Bool {
        guard system.managed, !system.activated else { soundless = nil; return false }
        if interrupted { soundless = nil; return false }
        if soundless == nil { soundless = now; ownSound = runsOwnSound ? now : now + 6 }
        guard let since = soundless else { return false }
        guard now - since < 10 else {
            CallLog.add("No sound for 10 seconds, call ended")
            endSilent()
            return false
        }
        guard now >= ownSound else { return false }
        ownSound = now + 2
        return true
    }

    private func ensureAudio() {
        guard audioRecovery == nil, current.state == .active, current.allowed,
              authorized?.id == current.id else { return }
        let now = ProcessInfo.processInfo.systemUptime
        // iOS doesn’t always say when an interruption is over.
        if interrupted && now - interruptedSince > 30 { interrupted = false }
        if let audio {
            guard now >= audioCheck, !interrupted, !current.reconnecting else { return }
            audioCheck = now + 0.5
            guard audio.running else { soundStopped(audio); return }
            let counts = audio.monitor.counts
            if audio.way == .listen {
                guard now - soundSince > microphonePause else { return }
                microphonePause = min(60,microphonePause * 2)
                CallLog.add("Trying the microphone again")
                soundWay = .plain
                restartAudio()
            } else if !muted && audio.monitor.stalled(at:now) {
                // A failed route switch can leave a running engine that brings nothing. The call goes on meanwhile.
                CallLog.add("The microphone gave nothing (brought \(counts.brought), used \(counts.used)), " + audio.words)
                // What has worked for long may simply be started anew.
                if now - soundSince < 20 { nextWay() }
                restartAudio()
            } else if microphoneLost && counts.used > 0 {
                microphoneLost = false
                microphonePause = 10
                if problem == Self.unheard { problem = nil }
                CallLog.add("The microphone works again")
            }
            return
        }
        if let starting {
            guard now - starting.since > 10 else { return }
            CallLog.add("Starting the sound took over 10 seconds, call ended")
            endSilent()
            return
        }
        let granted = AVAudioApplication.shared.recordPermission == .granted
        guard granted else { end(); return }
        let own = system.managed && !system.activated
        guard CallPolicy.capture(active:true,allowed:current.allowed,granted:granted,managed:system.managed,
                                 activated:system.activated || startsOwnSound(now),covered:covered,interrupted:interrupted) else { return }
        let stream = CallAudio()
        let managed = system.managed && !own, way = soundWay, quiet = muted || current.reconnecting
        starting = (stream,now)
        soundQueue.async { [weak self] in
            let result = Result { try stream.start(managed:managed,way:way,muted:quiet) }
            DispatchQueue.main.async { self?.started(stream,result,own:own) }
        }
    }

    private func started(_ stream: CallAudio, _ result: Result<Void,Error>, own: Bool) {
        // The call has ended meanwhile, or the sound is started anew. Then stopAudio has seen to it.
        guard starting?.sound === stream else { return }
        let took = ProcessInfo.processInfo.systemUptime - (starting?.since ?? 0)
        starting = nil
        switch result {
        case .success:
            stream.frames.mute(muted || current.reconnecting)
            stream.monitor.begins()
            audio = stream
            soundSince = ProcessInfo.processInfo.systemUptime
            failures = 0
            failing = nil
            if stream.way == .listen {
                microphoneLost = true
                problem = Self.unheard
            }
            if toneDue { stream.tone.start() }
            // It can have stopped again on the way here.
            audioCheck = stream.running ? ProcessInfo.processInfo.systemUptime + 2.5 : 0
            soundless = nil
            if own { runsOwnSound = true }
            // From a call before this one.
            if let notice = core.notice, notice == Self.silent || Self.endings.values.contains(notice) { core.notice = nil }
            CallLog.add((own ? "Sound started by SZ Chat itself" : "Sound started") + String(format:" in %.1f s, ",took) + stream.words)
            finishTask()
            soundChanged()
            if loudDue {
                loudDue = false
                // In a video call the phone is held in front of the face.
                if output?.kind == .phone, let loud = outputs.last { choose(loud) }
            }
        case .failure(let error):
            // iOS can have handed the sound over meanwhile.
            let deactivates = !system.activated
            soundQueue.async { stream.stop(session:deactivates) }
            CallLog.add("Sound didn’t start (\(stream.way.words)): \((error as? CallAudio.Raised)?.words ?? "\((error as NSError).code)")")
            // Until iOS hands it over, startsOwnSound says when to try again and when to give up.
            if own { return }
            let now = ProcessInfo.processInfo.systemUptime, since = failing ?? now
            failing = since
            // While something is being plugged in, nothing may start for a few seconds.
            // Listening only is the last way. It gets its turn after 10 seconds, and 5 of its own.
            if stream.way == .listen, failingListen == nil { failingListen = now }
            guard now - since < 10 || now - (failingListen ?? now) < 5 else { endSilent(); return }
            failures += 1
            let wait = [0.3,0.6,1,2][min(failures,4) - 1]
            if (microphoneLost || now + wait - since >= 10) && stream.way != .listen {
                // Without the microphone, but the friend is to be heard again.
                soundWay = .listen
                restartAudio()
                return
            }
            if failures % 2 == 0 { nextWay() }
            restartAudio(after:wait)
        }
    }

    private func invalidate() {
        token = UUID()
        scheduled?.cancel()
        clock?.cancel()
        clock = nil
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
        clock?.cancel()
        clock = nil
        let next = DispatchWorkItem { [weak self] in self?.poll() }
        scheduled = next
        guard current.state == .active else {
            DispatchQueue.main.asyncAfter(deadline:.now() + seconds, execute:next)
            return
        }
        // Each turn sends 20 ms of the microphone. In the background iOS runs ordinary timers late, several at once.
        let clock = DispatchSource.makeTimerSource(flags:.strict, queue:.main)
        clock.schedule(deadline:.now() + seconds, leeway:.milliseconds(1))
        clock.setEventHandler(handler:next)
        self.clock = clock
        clock.resume()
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
        // Also without sound: the other device waits for this before it shows or sends pictures.
        if current.state == .active && current.allowed {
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
            if self.current.state == .active && self.current.allowed && self.canShowVideo {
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
            let ended = current.state == .active ? Self.endings[reason] : nil
            if current.state == .incoming, ["answered_elsewhere","declined_elsewhere"].contains(reason) {
                settled = reason
                CallHistory.shared.elsewhere(current.id,taken:reason == "answered_elsewhere")
            }
            if current.state != .idle || authorized != nil { clear() }
            if outdated { core.notice = "\(name) needs a newer version of SZ Chat to take this call." }
            else if let ended { core.notice = ended }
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
        if current.state == .active && current.interrupted != next.interrupted {
            CallLog.add(next.interrupted ? "Connection interrupted" : "Connection back")
            toneDue = next.interrupted
            if toneDue { audio?.tone.start() }
        }
        // Heard again. That can be up to a second before the connection counts as back.
        if !next.interrupted || !frames.isEmpty { toneDue = false; audio?.tone.stop() }
        let answered = next.state == .active && current.state != .active
        if answered { since = Date() }
        if current != next { current = next }
        if first { CallHistory.shared.began(next,video:withCamera) }
        if answered { CallLog.add("Connected") }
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
            window.rootViewController = UIHostingController(rootView:CallPanel(phone:self, video:video))
            window.rootViewController?.view.backgroundColor = .clear
            window.backgroundColor = .clear
            window.alpha = UIAccessibility.isReduceMotionEnabled ? 1 : 0
            window.isHidden = false
            if window.alpha == 0 { UIView.animate(withDuration:0.2) { window.alpha = 1 } }
            panel = window
            window.takeKey()
            scene.quietBelow()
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
        guard enabled, !busy else { end(); return }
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
    /// - Parameter silent: the sound didn’t start here. The other person is told, they would only see the call end.
    private func release(_ id: String, unanswered: Bool = false, silent: Bool = false) {
        guard core.ready && !id.isEmpty else { return }
        var fields: JSON = ["call_id":id]
        if unanswered { fields["unanswered"] = true }
        if silent { fields["reason"] = "no_sound" }
        core.call("call_end", fields, failure:{ _ in }, done:nil)
    }

    /// The person ends or declines it.
    func hangUp() {
        if current.state == .incoming { CallHistory.shared.declined(current.id) }
        end(byPerson:true)
    }

    private func endSilent() {
        end(silent:true)
        core.notice = Self.silent
    }

    func end(byPerson: Bool = false, silent: Bool = false) {
        invalidate()
        let id = current.id
        // Whoever tapped Answer has seen the call.
        let unanswered = !byPerson && current.state == .incoming && !busy && authorized?.id != id
        clear(local:true)
        release(id,unanswered:unanswered,silent:silent)
        schedule(0.8)
    }

    private func clear(local: Bool = false) {
        system.finish(local:local,reason:settled == "answered_elsewhere" ? .answeredElsewhere : settled == "declined_elsewhere" ? .declinedElsewhere
                      : current.state == .incoming ? .unanswered : .remoteEnded)
        settled = ""
        if current.state != .idle { CallLog.add("Ended" + (current.state == .active ? " after \(Int(-since.timeIntervalSinceNow)) s" : " before it connected") + (local ? " here" : " by the other side or the connection")) }
        if current.state != .idle { CallHistory.shared.ended(current,since:since,answering:busy || authorized?.id == current.id) }
        finishTask()
        video.clear()
        toneDue = false
        stopAudio(ending:true)
        interrupted = false
        soundless = nil
        runsOwnSound = false
        soundWay = .first
        resumes = 0
        failures = 0
        failing = nil
        microphoneLost = false
        microphonePause = 10
        panel?.giveKey()
        panel?.isHidden = true
        panel?.windowScene?.quietBelow()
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
            CallBackground(active:call.state == .active,lost:call.lost)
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
                    if call.lost { Text("Reconnecting…").shown().font(.caption.bold()) }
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
                        Text(verbatim:(call.hostName.nonempty ?? "Someone in the group") + " started this call.")
                            .font(.footnote).lineLimit(2)
                    }
                } else if !stage { Label(phone.withCamera ? "Video call" : "Voice call", systemImage:"lock.fill").shown().font(.subheadline) }
                if !stage && !call.conference && call.state == .active {
                    if call.lost { Label("Reconnecting…",systemImage:"arrow.triangle.2.circlepath").shown().font(.subheadline.bold()) }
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
