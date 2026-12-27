import Foundation
import Combine
import PushKit
import Security
import UIKit
import UserNotifications

struct PushAccount: Equatable, Codable {
    let friendsID: String
    let deviceID: String
}

private struct PushRegistration: Codable {
    let account: PushAccount
    let environment: String
    let target: String
    let key: Data
    var replay = PushReplay()
    var messages = false
    var calls = false
    var messageToken: String?
    var callToken: String?

    static func create(account: PushAccount, environment: String) -> Self? {
        var key = Data(count: 32)
        let status = key.withUnsafeMutableBytes {
            SecRandomCopyBytes(kSecRandomDefault, 32, $0.baseAddress!)
        }
        guard status == errSecSuccess else { return nil }
        return Self(account: account, environment: environment, target: UUID().uuidString.lowercased(), key: key)
    }

    private static var query: [String: Any] {
        [kSecClass as String: kSecClassGenericPassword,
         kSecAttrService as String: "app.shenzhen.messenger.push-wake",
         kSecAttrAccount as String: "v1"]
    }

    static func load() -> Self? {
        var query = Self.query
        query[kSecReturnData as String] = true
        query[kSecMatchLimit as String] = kSecMatchLimitOne
        var result: CFTypeRef?
        guard SecItemCopyMatching(query as CFDictionary, &result) == errSecSuccess, let data = result as? Data else { return nil }
        return try? JSONDecoder().decode(Self.self, from: data)
    }

    func save() -> Bool {
        guard let data = try? JSONEncoder().encode(self) else { return false }
        let update = SecItemUpdate(Self.query as CFDictionary, [kSecValueData as String: data] as CFDictionary)
        if update == errSecSuccess { return true }
        guard update == errSecItemNotFound else { return false }
        var add = Self.query
        add[kSecValueData as String] = data
        // Available when locked after first unlock, never migrated to another device.
        add[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        return SecItemAdd(add as CFDictionary, nil) == errSecSuccess
    }
}

/// UIKit and PushKit deliver events on the main queue. The helper proves
/// account ownership and contacts the opted-in provider on behalf of the app.
final class PushWake: NSObject, PKPushRegistryDelegate, ObservableObject {
    static let shared = PushWake()
    private let environment: String?
    private var registry: PKPushRegistry?
    private var registration: PushRegistration?
    private var messageToken: String?
    private var callToken: String?
    private var messageRequested = false
    private var retryToken: DispatchWorkItem?
    @Published private(set) var callsRegistered = false
    private var messageAuthorized: Bool?
    /// The host has everything it needs, as far as it was known last.
    private var finished = false
    private var checkingPermission = false
    private var presenting = false
    private var request: UUID?
    private var sent: TokenSet?
    private var retryAt: TimeInterval = 0
    private var retry: DispatchWorkItem?
    private var retries = 0
    /// When the host said yes last. It can lose an address later, and an app that runs on for days wouldn't notice.
    private var confirmed = Date.distantPast
    private var due = false
    /// iOS lets the app run on in the background until the host knows how to wake it.
    private var finishing = UIBackgroundTaskIdentifier.invalid
    private var mayRegister: Bool { presenting || finishing != .invalid }
    private var fetches: [Fetch] = []
    /// Something a push announced is being fetched.
    var fetching: Bool { !fetches.isEmpty }

    private struct TokenSet: Equatable {
        let target: String
        let messages: String?
        let calls: String?
        let sound: Bool
    }

    private final class Fetch {
        let hint: PushEnvelope
        let account: PushAccount
        let completion: (UIBackgroundFetchResult) -> Void
        let came = Date()
        var submitted = false

        init(hint: PushEnvelope, account: PushAccount, completion: @escaping (UIBackgroundFetchResult) -> Void) {
            self.hint = hint
            self.account = account
            self.completion = completion
        }
    }

    private override init() {
        #if targetEnvironment(simulator) || LOCAL_ONLY
        environment = nil
        #else
        let value = Bundle.main.object(forInfoDictionaryKey: "SZPushEnvironment") as? String
        environment = value.flatMap { ["development", "production"].contains($0) ? $0 : nil }
        #endif
        super.init()
    }

    func launch() {
        guard environment != nil else { return }
        if !FirstUnlock.over {
            // iOS hands over a call only to an app that listens, and ends one that doesn’t show it. Nothing else can be
            // read yet, so the call is shown and ends.
            registerChannels(messages: false, calls: true)
        }
        FirstUnlock.then { self.listen() }
    }

    private func listen() {
        guard let environment, let saved = PushRegistration.load(), saved.environment == environment else { return }
        registration = saved
        messageToken = saved.messageToken
        // iOS may have given a new one while the iPhone was locked.
        callToken = callToken ?? saved.callToken
        registerChannels(messages: saved.messages, calls: saved.calls && ringWhileLocked)
    }

    func focus(_ active: Bool) {
        presenting = active
        retry?.cancel()
        retry = nil
        retryAt = 0
        retries = 0
        if active, sent?.messages != nil || sent?.calls != nil, abs(confirmed.timeIntervalSinceNow) > 6 * 3600 {
            due = true
            // The address itself may be used up. A new one from iOS goes to the host as soon as it is here.
            if messageRequested { UIApplication.shared.registerForRemoteNotifications() }
            if let now = registry?.pushToken(for: .voIP) { callToken = encodedToken(now) }
        }
        if active { permissionsChanged() }
        sync()
        // Many people open the app for a moment only, or leave right after the question about notifications.
        if !active { finishLater() }
    }

    /// The answer to the question of iOS. The app isn’t in front again yet, and may not be for long.
    func answered(_ allowed: Bool) {
        guard environment != nil else { return }
        messageAuthorized = allowed
        retryAt = 0
        retries = 0
        sync()
        finishLater()
    }

    private func finishLater() {
        let core = Friends.shared
        guard environment != nil, finishing == .invalid, !finished, !core.ready || core.supportsPushWake else { return }
        finishing = UIApplication.shared.beginBackgroundTask(withName: "Notifications") { [weak self] in
            self?.finishedLater()
        }
        guard finishing != .invalid else { return }
        let mine = finishing
        DispatchQueue.main.asyncAfter(deadline: .now() + 25) { [weak self] in
            if self?.finishing == mine { self?.finishedLater() }
        }
        keepAwake()
        sync()
    }

    private func finishedLater() {
        guard finishing != .invalid else { return }
        let task = finishing
        finishing = .invalid
        if !presenting { retry?.cancel(); retry = nil }
        keepAwake()
        UIApplication.shared.endBackgroundTask(task)
    }

    private func keepAwake() { DirectCalls.shared.pushRefresh(active: finishing != .invalid || !fetches.isEmpty) }

    func permissionsChanged() {
        guard environment != nil, presenting, !checkingPermission else { return }
        checkingPermission = true
        UNUserNotificationCenter.current().getNotificationSettings { [weak self] settings in
            let allowed = [.authorized, .provisional, .ephemeral].contains(settings.authorizationStatus)
            DispatchQueue.main.async {
                guard let self else { return }
                self.checkingPermission = false
                self.messageAuthorized = allowed
                self.sync()
            }
        }
    }

    func disconnected() {
        callsRegistered = false
        finished = false
        request = nil
        sent = nil
        due = false
    }

    /// The service waits a few seconds for the host itself, so the first tries follow each other closely.
    private func retryRegistration() {
        request = nil
        let wait: TimeInterval = retries < 6 ? 2 : 30
        retries += 1
        retryAt = ProcessInfo.processInfo.systemUptime + wait
        retry?.cancel()
        guard mayRegister else { retry = nil; return }
        let work = DispatchWorkItem { [weak self] in
            guard let self, self.mayRegister else { return }
            self.retry = nil
            self.retryAt = 0
            self.sync()
        }
        retry = work
        DispatchQueue.main.asyncAfter(deadline: .now() + wait, execute: work)
    }

    private var ringWhileLocked: Bool { UserDefaults.standard.object(forKey: "backgroundCallRinging") as? Bool ?? true }

    private func registerChannels(messages: Bool, calls: Bool) {
        if messages != messageRequested {
            messageRequested = messages
            if messages { UIApplication.shared.registerForRemoteNotifications() }
            else {
                retryToken?.cancel()
                retryToken = nil
                UIApplication.shared.unregisterForRemoteNotifications()
            }
        }
        if !messages { messageToken = nil }
        if calls, registry == nil {
            let next = PKPushRegistry(queue: .main)
            next.delegate = self
            registry = next
            next.desiredPushTypes = [.voIP]
        } else if !calls, let registry {
            registry.desiredPushTypes = []
            self.registry = nil
        }
        if !calls { callToken = nil; callsRegistered = false }
    }

    func sync() {
        guard let environment else { return }
        let core = Friends.shared
        advanceFetch(core)
        guard core.ready, let account = core.pushAccount else { return }
        DirectCalls.shared.pushBindingChanged()
        guard core.supportsPushWake else {
            registerChannels(messages: false, calls: false)
            if var saved = registration, saved.calls || saved.messages {
                saved.calls = false
                saved.messages = false
                if saved.save() { registration = saved }
            }
            return
        }
        let prefs = core.settings.object("notifications").object("enabled")
        let messagePreference = prefs.isEmpty ? registration?.messages == true : prefs.flag("value")
        let messages = messagePreference && (messageAuthorized ?? (registration?.messages == true))
        let calls = ringWhileLocked && core.supportsCalls
        if registration?.account != account || registration?.environment != environment {
            callsRegistered = false
            request = nil
            sent = nil
            retry?.cancel()
            retry = nil
            retryAt = 0
            guard let initial = PushRegistration.create(account: account, environment: environment), initial.save() else {
                registration = nil
                return
            }
            registration = initial
        }
        guard var local = registration else { return }
        // Stop accepting revoked channels immediately, even if the provider is unreachable.
        if (!messages && local.messages) || (!calls && local.calls) {
            local.messages = local.messages && messages
            local.calls = local.calls && calls
            registration = local
            _ = local.save()
        }
        if mayRegister || registry != nil || messageRequested { registerChannels(messages: messages, calls: calls) }
        let desired = TokenSet(target: local.target, messages: messages ? messageToken : nil, calls: calls ? callToken : nil, sound: PrivateNotifications.sounds)
        if desired.calls != sent?.calls, callsRegistered { callsRegistered = false }
        let nothing = !messages && !calls && local.messageToken == nil && local.callToken == nil && sent == nil
        finished = nothing || (!messages || messageToken != nil) && (!calls || callToken != nil) && sent == desired && !due
        if finished { finishedLater() }
        guard mayRegister, sent != desired || due, request == nil, ProcessInfo.processInfo.systemUptime >= retryAt else { return }
        let hasTokens = desired.messages != nil || desired.calls != nil
        let hadTokens = local.messageToken != nil || local.callToken != nil ||
            sent?.messages != nil || sent?.calls != nil
        // An enabled registration may still be waiting for its first APNs token.
        guard hasTokens || hadTokens else { return }
        let generation = UUID()
        request = generation
        var fields: JSON = ["target": local.target]
        if hasTokens {
            fields["environment"] = environment
            fields["wake_key"] = local.key.base64EncodedString()
            if let token = desired.messages {
                fields["message_token"] = token
                // The host may show “New message” itself, which also arrives when the app was closed.
                fields["alert"] = 1
                fields["sound"] = desired.sound ? 1 : 0
            }
            if let token = desired.calls { fields["voip_token"] = token }
        }
        core.call(hasTokens ? "push_register" : "push_unregister", fields, showResultMessage: false, failure: { [weak self] _ in
            guard let self, self.request == generation else { return }
            self.retryRegistration()
        }, done: { [weak self] _ in
            guard let self, self.request == generation, var saved = self.registration,
                  saved.target == desired.target else { return }
            self.request = nil
            self.retries = 0
            self.sent = desired
            self.confirmed = Date()
            self.due = false
            saved.messages = desired.messages != nil && desired.messages == self.messageToken && self.messageRequested
            saved.calls = desired.calls != nil && desired.calls == self.callToken && self.ringWhileLocked
            saved.messageToken = desired.messages
            saved.callToken = desired.calls
            self.registration = saved
            self.callsRegistered = saved.save() && saved.calls
            self.sync()
        })
        DispatchQueue.main.asyncAfter(deadline: .now() + 8) { [weak self] in
            guard let self, self.request == generation else { return }
            self.retryRegistration()
        }
    }

    private func encodedToken(_ bytes: Data) -> String? {
        guard (16...256).contains(bytes.count) else { return nil }
        return bytes.map { String(format: "%02x", $0) }.joined()
    }

    func remoteToken(_ token: Data?) {
        guard environment != nil else { return }
        guard messageRequested else { return }
        retryToken?.cancel()
        retryToken = nil
        guard let token, let encoded = encodedToken(token) else {
            // A transient APNs error does not revoke a previously issued token.
            // Avoid repeatedly submitting the same mailbox registration.
            let work = DispatchWorkItem { [weak self] in
                guard let self, self.messageRequested else { return }
                self.retryToken = nil
                UIApplication.shared.registerForRemoteNotifications()
            }
            retryToken = work
            DispatchQueue.main.asyncAfter(deadline: .now() + 30, execute: work)
            return
        }
        messageToken = encoded
        sync()
    }

    func pushRegistry(_ registry: PKPushRegistry, didUpdate credentials: PKPushCredentials, for type: PKPushType) {
        guard registry === self.registry, type == .voIP else { return }
        callToken = encodedToken(credentials.token)
        sync()
    }

    func pushRegistry(_ registry: PKPushRegistry, didInvalidatePushTokenFor type: PKPushType) {
        guard registry === self.registry, type == .voIP else { return }
        callToken = nil
        sync()
    }

    private func verify(_ payload: [AnyHashable: Any], kind: PushEnvelope.Kind) -> (PushEnvelope, PushAccount, Bool)? {
        guard let environment, var saved = registration, saved.environment == environment,
              kind == .call ? saved.calls && ringWhileLocked : saved.messages && messageAuthorized != false else { return nil }
        let now = Int(Date().timeIntervalSince1970)
        guard let hint = PushEnvelope.validate(payload, expected: kind, target: saved.target, key: saved.key, now: now) else { return nil }
        let fresh = saved.replay.record(hint, now: now)
        if fresh {
            guard saved.save() else { return nil }
            registration = saved
        }
        return (hint, saved.account, fresh)
    }

    func pushRegistry(_ registry: PKPushRegistry, didReceiveIncomingPushWith payload: PKPushPayload,
                      for type: PKPushType, completion: @escaping () -> Void) {
        guard type == .voIP else { completion(); return }
        receiveCall(payload.dictionaryPayload, mustReport: true, completion: completion)
    }

    @available(iOS 26.4, *)
    func pushRegistry(_ registry: PKPushRegistry, didReceiveIncomingVoIPPushWith payload: PKPushPayload,
                      metadata: PKVoIPPushMetadata, withCompletionHandler completion: @escaping () -> Void) {
        receiveCall(payload.dictionaryPayload, mustReport: metadata.mustReport, completion: completion)
    }

    private func receiveCall(_ payload: [AnyHashable: Any], mustReport: Bool, completion: @escaping () -> Void) {
        FirstUnlock.look()
        let verified = verify(payload, kind: .call)
        DirectCalls.shared.receivePushCall(id: verified?.0.callID, account: verified?.1, fresh: verified?.2 == true,
                                            mustReport: mustReport, completion: completion)
    }

    func receiveMessage(_ payload: [AnyHashable: Any], completion: @escaping (UIBackgroundFetchResult) -> Void) {
        FirstUnlock.look()
        guard fetches.count < 4, let (hint, account, fresh) = verify(payload, kind: .message), fresh else {
            completion(.noData)
            return
        }
        let work = Fetch(hint: hint, account: account, completion: completion)
        fetches.append(work)
        if hint.visible { PrivateNotifications.shared.announced(hint, came: work.came) }
        keepAwake()
        advanceFetch(Friends.shared)
        DispatchQueue.main.asyncAfter(deadline: .now() + 18) { [weak self, weak work] in
            if let work { self?.finish(work, .failed) }
        }
    }

    private func advanceFetch(_ core: Friends) {
        guard let work = fetches.first, !work.submitted, let account = core.pushAccount, core.ready else { return }
        guard account == work.account, core.supportsPushWake else { finish(work, .noData); return }
        work.submitted = true
        friends_foreground(true)
        core.call("push_refresh", ["event": work.hint.event], showResultMessage: false, failure: { [weak self, weak work] _ in
            if let work { self?.finish(work, .failed) }
        }, done: { [weak self, weak work] result in
            guard let work else { return }
            // What came has its own notification by now, unless it is muted or was read elsewhere.
            if result.flag("changed") || result.flag("checked") { PrivateNotifications.shared.replaced(came: work.came) }
            self?.finish(work, result.flag("changed") ? .newData : .noData)
        })
    }

    private func finish(_ work: Fetch, _ result: UIBackgroundFetchResult) {
        guard let index = fetches.firstIndex(where: { $0 === work }) else { return }
        fetches.remove(at: index)
        PrivateNotifications.shared.settled(work.hint)
        keepAwake()
        // Whoever writes next must find this phone at rest, or no push comes.
        if fetches.isEmpty { Leaving.shared.left() }
        work.completion(result)
        if index == 0, !fetches.isEmpty { advanceFetch(Friends.shared) }
    }
}

extension Friends {
    /// While the app is closed, the host decides what rings here. Many people close it right after muting a chat, so
    /// iOS is asked to let it run until the host knows.
    /// `withFolder`: not muted itself, but it does what its folders do. `always`: notifies whatever they do.
    func mute(_ id: String, _ muted: Bool, until: Date? = nil, withFolder: Bool = false, always: Bool = false, showResultMessage: Bool = true,
              failure: ((JSON) -> Void)? = nil, done: ((JSON) -> Void)? = nil) {
        var what: JSON = ["conversation_id": id]
        if withFolder { what["with_folder"] = true }
        if always && exceptsAhead { what["always_notify"] = true }
        setMuted("set_muted", what, muted, until: until,
                 showResultMessage: showResultMessage, failure: failure, done: done)
    }

    func setMuted(_ request: String, _ what: JSON, _ muted: Bool, until: Date?, showResultMessage: Bool = true,
                  failure: ((JSON) -> Void)? = nil, done: ((JSON) -> Void)? = nil) {
        var fields = what
        fields["muted"] = muted
        // Without an end, for good.
        if muted, let until { fields["until_ms"] = Int(until.timeIntervalSince1970 * 1000) }
        if supportsPushMutes {
            var time = UIBackgroundTaskIdentifier.invalid
            var open = true
            let end = {
                guard open else { return }
                open = false
                UIApplication.shared.endBackgroundTask(time)
            }
            time = UIApplication.shared.beginBackgroundTask(withName: "Mute") { MainActor.assumeIsolated { end() } }
            // The service answers within 20 seconds, unless it stopped or refused the change.
            DispatchQueue.main.asyncAfter(deadline: .now() + 25) { end() }
            call(request, fields, showResultMessage: showResultMessage,
                 // Without one, the app says itself what went wrong.
                 failure: failure.map { tell in { error in tell(error); end() } }, done: { [weak self] result in
                done?(result)
                guard let self else { return end() }
                self.call("push_mutes", [:], showResultMessage: false, failure: { _ in end() }) { _ in end() }
            })
        } else {
            call(request, fields, showResultMessage: showResultMessage, failure: failure, done: done)
        }
    }
}
