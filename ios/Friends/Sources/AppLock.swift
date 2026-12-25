import Combine
import LocalAuthentication
import SwiftUI
import UIKit

/// Locks the app some time after the person left it, and whenever it starts anew. The iPhone itself asks for the face,
/// the finger or its passcode, so there is no code of ours that could be forgotten.
///
/// What was open stays open under the lock, with what was typed. It is covered by a window of its own, not read out,
/// and marks nothing as read.
final class AppLock: ObservableObject {
    static let shared = AppLock()
    /// What was chosen. A call can start the app before the iPhone was unlocked for the first time, when the usual
    /// settings answer as if nothing had been saved. So it has a file of its own that can be read then too.
    private struct Choice: Codable {
        var on = false
        /// How long after leaving the app, in seconds.
        var after = 60

        private static var file: URL? {
            try? FileManager.default.url(for:.applicationSupportDirectory,in:.userDomainMask,appropriateFor:nil,create:true).appendingPathComponent("AppLock.json")
        }
        /// Nil when there may be a choice that can’t be read.
        static func read() -> Choice? {
            guard let file else { return nil }
            do { return try JSONDecoder().decode(Choice.self,from:Data(contentsOf:file)) }
            catch CocoaError.fileReadNoSuchFile { return Choice() }
            catch { return nil }
        }
        func save() -> Bool {
            guard let file = Self.file, let data = try? JSONEncoder().encode(self) else { return false }
            return (try? data.write(to:file,options:[.atomic,.noFileProtection])) != nil
        }
    }

    private var known: Bool
    @Published private var choice: Choice
    var on: Bool { choice.on }
    var after: Int { choice.after }
    /// The app is in front.
    @Published private(set) var active = false
    @Published private var closed = false
    /// The passcode may have been taken off since. Then there is nothing left to ask for.
    @Published private var secure = true
    var locked: Bool { on && closed && secure }

    private var window: UIWindow?
    private weak var scene: UIWindowScene?
    private var left: ContinuousClock.Instant?
    private var away = true
    private var context: LAContext?
    /// Asks by itself once each time the app is opened. Saying no there must not ask again at once.
    private var offers = true
    private var watching = [AnyCancellable]()

    private init() {
        let read = Choice.read()
        known = read != nil
        choice = read ?? Choice(on:true)
    }

    /// Called before anything is on the screen.
    func install() {
        closed = on
        if known { LockShared.set(on) }
        if on { secure = Self.hasPasscode }
        watch(UIScene.willConnectNotification) { lock,note in
            lock.scene = note.object as? UIWindowScene
            lock.place()
        }
        watch(UIScene.willEnterForegroundNotification) { lock,_ in lock.entered() }
        watch(UIScene.didActivateNotification) { lock,_ in
            lock.active = true
            lock.place()
        }
        watch(UIScene.willDeactivateNotification) { lock,_ in
            lock.active = false
            lock.place()
        }
        watch(UIScene.didEnterBackgroundNotification) { lock,_ in
            lock.away = true
            if lock.context == nil { lock.leave() }
        }
        // Something may still open under the lock, as the answer to what was tapped before.
        watch(UIWindow.didBecomeKeyNotification) { lock,note in
            guard lock.locked, let other = note.object as? UIWindow, other !== lock.window, !(other is CallWindow) else { return }
            DispatchQueue.main.async { lock.takeKeyboard() }
        }
        watch(UIResponder.keyboardWillShowNotification) { lock,_ in
            if lock.locked && lock.scene?.keyWindow is CallWindow == false { lock.takeKeyboard() }
        }
    }

    private func watch(_ name: Notification.Name, _ act: @escaping (AppLock, Notification) -> Void) {
        NotificationCenter.default.publisher(for:name).sink { [weak self] note in if let self { act(self,note) } }.store(in:&watching)
    }

    /// Only a missing passcode counts: Face ID that is switched off or blocked still leaves the passcode.
    static var hasPasscode: Bool {
        var error: NSError?
        return LAContext().canEvaluatePolicy(.deviceOwnerAuthentication,error:&error) || error?.code != LAError.passcodeNotSet.rawValue
    }

    /// As people know it: their face, their finger, or only the passcode.
    static var means: String {
        let context = LAContext()
        context.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics,error:nil)
        let passcode = "your \(UIDevice.current.model)’s passcode"
        switch context.biometryType {
        case .faceID: return "Face ID or " + passcode
        case .touchID: return "Touch ID or " + passcode
        default: return passcode
        }
    }

    private func entered() {
        let before = locked
        away = false
        offers = true
        if on { secure = Self.hasPasscode }
        // This clock goes on while the iPhone sleeps, and nobody can set it.
        if on, !closed, let left, .now - left >= .seconds(after) { closed = true }
        left = nil
        changed(before)
    }

    private func leave() {
        guard on, !closed else { return }
        left = .now
        if after == 0 {
            let before = locked
            closed = true
            changed(before)
        }
    }

    private func changed(_ before: Bool) {
        if locked != before {
            if locked { MainActor.assumeIsolated { VoicePlayer.shared.stop() } }
            Friends.shared.lockChanged()
        }
        place()
    }

    func set(_ value: Bool) {
        let before = locked
        var next = choice
        next.on = value
        // First of all: a message that comes in between must already say nothing.
        if value { LockShared.set(true) }
        guard next.save() else {
            LockShared.set(on)
            Friends.shared.notice = "Couldn’t save this. Try again."
            return
        }
        LockShared.set(value)
        choice = next
        closed = false
        secure = true
        if value { PrivateNotifications.shared.hideText() }
        changed(before)
    }

    func lockAfter(_ seconds: Int) {
        var next = choice
        next.after = seconds
        guard next.save() else { Friends.shared.notice = "Couldn’t save this. Try again."; return }
        choice = next
    }

    /// Lets the iPhone ask. `passed` runs only after the right face, finger or passcode.
    func ask(_ reason: String, _ passed: @escaping () -> Void) {
        guard context == nil else { return }
        let context = LAContext()
        self.context = context
        context.evaluatePolicy(.deviceOwnerAuthentication,localizedReason:reason) { ok,_ in
            DispatchQueue.main.async {
                self.context = nil
                if ok { passed() }
                // The person can leave the app while it asks.
                if self.away { self.leave() }
            }
        }
    }

    func unlock() {
        ask("Unlock SZ Chat") {
            let before = self.locked
            if !self.known, let read = Choice.read() {
                self.known = true
                self.choice = read
                LockShared.set(read.on)
            }
            self.closed = false
            self.left = nil
            self.changed(before)
        }
    }

    /// Not over a call that is being answered or going on.
    func offer() {
        guard locked, active, offers, DirectCalls.shared.idleForRelay else { return }
        offers = false
        unlock()
    }

    // MARK: The window

    /// Above the app with all its sheets and what feedback opens, below a call.
    private static let level = UIWindow.Level.normal + 0.75

    private func place() {
        // While the app isn’t in front it also covers what comes from the system, such as the choice of photos.
        let covers = locked || on && secure && !active
        if covers, window == nil, let scene {
            let window = UIWindow(windowScene:scene)
            window.windowLevel = Self.level
            window.accessibilityViewIsModal = true
            window.rootViewController = UIHostingController(rootView:LockScreen().modifier(AppearanceModifier()))
            window.rootViewController?.view.backgroundColor = .systemBackground
            self.window = window
        }
        guard let window else { return }
        if covers {
            window.isHidden = false
            if locked && !window.isKeyWindow { takeKeyboard() }
        } else if !window.isHidden {
            let had = window.isKeyWindow
            window.isHidden = true
            if had { scene?.windows.first { $0.windowLevel == .normal && $0.rootViewController != nil && !$0.isHidden }?.makeKey() }
        }
        Feedback.shared.place()
    }

    private func takeKeyboard() {
        guard locked, let window else { return }
        for other in scene?.windows ?? [] where other !== window && !(other is CallWindow) { other.endEditing(true) }
        if scene?.keyWindow is CallWindow == false { window.makeKey() }
    }
}

private struct LockScreen: View {
    @ObservedObject private var lock = AppLock.shared
    @ObservedObject private var phone = DirectCalls.shared

    private struct Turn: Equatable { let ask: Bool }

    var body: some View {
        ZStack {
            Color(uiColor:.systemBackground).ignoresSafeArea()
            if lock.locked && lock.active {
                VStack(spacing:18) {
                    Image(systemName:"lock.fill").shown().font(.system(size:52)).foregroundStyle(.tint)
                    Words("SZ Chat is locked").font(.title2.weight(.semibold))
                    Button(words:"Unlock") { lock.unlock() }.buttonStyle(.borderedProminent).controlSize(.large)
                }.padding(32).multilineTextAlignment(.center)
            } else {
                Image(systemName:"lock.fill").shown().font(.largeTitle).foregroundStyle(.secondary).accessibilityHidden(true)
            }
        }
        .task(id:Turn(ask:lock.locked && lock.active && phone.current.state == .idle)) {
            // An answered call that brought the app to the front is known a moment later.
            guard (try? await Task.sleep(for:.milliseconds(200))) != nil else { return }
            lock.offer()
        }
    }
}

struct AppLockPage: View {
    @EnvironmentObject private var core: Friends
    @ObservedObject private var lock = AppLock.shared
    @State private var passcode = AppLock.hasPasscode
    private static let delays = [(0,"At once"),(60,"After 1 minute"),(300,"After 5 minutes"),(3600,"After 1 hour")]

    var body: some View {
        let device = UIDevice.current.model
        Form {
            if !passcode && !lock.on {
                Section {
                    Text("Your \(device) needs a passcode first. You can set one up in the Settings app.").shown().foregroundStyle(.secondary)
                }
            } else {
                Section {
                    Toggle(words:"Lock SZ Chat",isOn:Binding(get:{ lock.on },set:{ value in
                        lock.ask(value ? "Lock SZ Chat" : "Turn off the lock") { lock.set(value) }
                    }))
                } footer: {
                    Text("Opens only with \(AppLock.means). SZ Chat has no code of its own.").shown()
                }
            }
            if lock.on {
                Section {
                    Picker(selection:Binding(get:{ lock.after },set:lock.lockAfter)) {
                        ForEach(Self.delays,id:\.0) { Text(verbatim:$0.1).shown().tag($0.0) }
                    } label: { EmptyView() }.pickerStyle(.inline).labelsHidden()
                } header: { Words("When you leave SZ Chat, lock it") } footer: {
                    VStack(alignment:.leading,spacing:8) {
                        Words("While this is on, notifications don’t say who wrote or what. You can answer calls without unlocking.")
                        if !core.carrierIDs.isEmpty { Words("Linked apps can still do what you allowed them.") }
                    }
                }
            }
        }
        .screen("App lock").navigationBarTitleDisplayMode(.inline)
        .onChange(of:lock.active) { _,active in if active { passcode = AppLock.hasPasscode } }
    }
}
