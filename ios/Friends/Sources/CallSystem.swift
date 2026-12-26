import AVFoundation
import CallKit
import Foundation

/// Each helper call has one unrelated system UUID. No friend ID, name or
/// conversation is passed to CallKit, Siri or the system call history.
final class CallSystem: NSObject, CXProviderDelegate {
    private weak var phone: DirectCalls?
    private let provider: CXProvider
    private let controller = CXCallController()
    private var binding = CallBinding()
    private var ending = Set<UUID>()
    private var answered = false
    private struct Provisional {
        let callID: String
        let uuid: UUID
        var answered = false
    }
    private var provisional: Provisional?
    // Declined on the ringing screen before the caller's invite arrived.
    private var declined = Set<String>()
    private var reported: [String: (uuid: UUID, until: Date)] = [:]
    private var started = false
    private var connected = false
    /// Whether iOS has handed the sound over. It can do so before the caller’s invite is here, and
    /// takes it back after the call, so this belongs to no call and is only changed by iOS.
    private(set) var activated = false
    /// The call iOS handed the sound over for.
    private var activatedFor: UUID?
    var managed: Bool { binding.uuid != nil }

    init(_ owner: DirectCalls) {
        phone = owner
        let config = CXProviderConfiguration()
        config.maximumCallsPerCallGroup = 1
        config.maximumCallGroups = 1
        config.includesCallsInRecents = false
        config.supportedHandleTypes = [.generic]
        config.supportsVideo = true
        provider = CXProvider(configuration:config)
        super.init()
        provider.setDelegate(self,queue:.main)
    }

    private func update(provisional: Bool = false) -> CXCallUpdate {
        let update = CXCallUpdate()
        update.remoteHandle = CXHandle(type:.generic,value:"SZ Chat")
        update.localizedCallerName = !provisional && phone?.current.conference == true ? "Group call"
            : phone?.withCamera == true ? "Video call" : "Voice call"
        update.hasVideo = !provisional && phone?.withCamera == true
        update.supportsDTMF = false
        update.supportsHolding = false
        update.supportsGrouping = false
        update.supportsUngrouping = false
        return update
    }

    /// PushKit's required report happens synchronously, before the helper
    /// connection. The provisional UUID carries no peer or conversation.
    func reportWake(id callID: String?, fresh: Bool, required: Bool, completion: @escaping () -> Void) -> Bool {
        reported = reported.filter { $0.value.until > .now }
        if let callID {
            let live = phone?.current.id == callID ? binding.uuid : nil
            if let seen = live ?? (provisional?.callID == callID ? provisional?.uuid : nil) {
                if required { provider.reportNewIncomingCall(with: seen, update: update(provisional: true)) { _ in completion() } }
                else { completion() }
                return false
            }
            if fresh, reported[callID] == nil, !declined.contains(callID), binding.uuid == nil, provisional == nil {
                let uuid = UUID()
                provisional = Provisional(callID: callID, uuid: uuid)
                if reported.count < 128 { reported[callID] = (uuid, Date().addingTimeInterval(30)) }
                provider.reportNewIncomingCall(with: uuid, update: update(provisional: true)) { [weak self] error in
                    DispatchQueue.main.async { CallLog.add(error == nil ? "Call shown, SZ Chat was closed or in the background" : "iOS didn’t show the call: \((error as NSError?)?.code ?? 0)") }
                    completion()
                    DispatchQueue.main.async {
                        guard let self else { return }
                        if self.provisional?.uuid != uuid && self.binding.uuid != uuid {
                            if error == nil { self.provider.reportCall(with: uuid, endedAt: nil, reason: .failed) }
                        } else if error != nil {
                            self.abandonWake(callID)
                            if self.binding.uuid == uuid { self.reset(); self.phone?.end() }
                            self.phone?.finishPushCall(callID)
                        }
                    }
                }
                // iOS hands the sound over only if it knows what for. After the report, which iOS doesn’t wait for long.
                CallAudio.prepareSession()
                return true
            }
        }
        if required {
            // Older iOS requires an API report even for an invalid or late
            // delivery. Immediately end it without associating it with media.
            let uuid = callID.flatMap { reported[$0]?.uuid } ?? UUID()
            provider.reportNewIncomingCall(with: uuid, update: update(provisional: true)) { [weak self] error in
                if error == nil { self?.provider.reportCall(with: uuid, endedAt: nil, reason: .failed) }
                completion()
            }
        } else { completion() }
        return false
    }

    func abandonWake(_ callID: String) {
        guard let wake = provisional, wake.callID == callID else { return }
        CallLog.add(wake.answered ? "Answered, but the call didn’t reach this device" : "The announced call didn’t reach this device")
        provisional = nil
        provider.reportCall(with: wake.uuid, endedAt: nil, reason: .failed)
        if wake.answered { Friends.shared.notice = "Couldn’t connect the call. Try calling back." }
    }

    func wasDeclined(_ callID: String) -> Bool { declined.contains(callID) }

    func register(_ call: CallState) {
        if let wake = provisional, wake.callID == call.id, call.state == .incoming, call.allowed {
            guard let id = binding.register(call, as: wake.uuid) else { return }
            provisional = nil
            provider.reportCall(with: id, updated: update())
            CallLog.add("Call reached this device" + (wake.answered ? ", already answered" : "") + (activated ? ", sound already handed over" : ""))
            if wake.answered {
                answered = true
                phone?.answerFromSystem()
            }
            return
        }
        guard let id = binding.register(call) else { return }
        if call.state == .incoming {
            CallAudio.prepareSession()
            provider.reportNewIncomingCall(with:id,update:update()) { [weak self] error in
                DispatchQueue.main.async {
                    guard let self else { return }
                    guard self.binding.uuid == id else {
                        if error == nil { self.provider.reportCall(with:id,endedAt:nil,reason:.remoteEnded) }
                        return
                    }
                    guard let error else { return }
                    let code = (error as NSError).code
                    self.reset()
                    // Never bypass a system call filter via an in-app ringer.
                    if code == CXErrorCodeIncomingCallError.filteredByDoNotDisturb.rawValue ||
                       code == CXErrorCodeIncomingCallError.filteredByBlockList.rawValue ||
                       self.phone?.covered == true { self.phone?.end() }
                }
            }
        } else {
            let action = CXStartCallAction(call:id,handle:CXHandle(type:.generic,value:"SZ Chat"))
            action.isVideo = phone?.withCamera == true
            request(action) { [weak self] in self?.reset() }
        }
    }

    func active() {
        guard let id = binding.uuid, started, !connected else { return }
        connected = true
        provider.reportOutgoingCall(with:id,connectedAt:Date())
    }

    private func request(_ action: CXCallAction, failed: @escaping () -> Void) {
        controller.request(CXTransaction(action:action)) { [weak self] error in
            guard error != nil else { return }
            DispatchQueue.main.async {
                guard self?.binding.uuid == action.callUUID else { return }
                failed()
            }
        }
    }

    func answer() {
        guard let id = binding.uuid else { return }
        request(CXAnswerCallAction(call:id)) { [weak self] in
            self?.phone?.problem = "Couldn’t answer. Try again."
        }
    }

    func mute(_ value: Bool) {
        guard let id = binding.uuid else { return }
        request(CXSetMutedCallAction(call:id,muted:value)) { [weak self] in
            self?.phone?.problem = "Use SZ Chat to control mute."
        }
    }

    private func reset() {
        binding = CallBinding()
        answered = false
        started = false
        connected = false
    }

    func finish(local: Bool, reason: CXCallEndedReason) {
        guard let id = binding.uuid else { return }
        reset()
        if local {
            ending.insert(id)
            controller.request(CXTransaction(action:CXEndCallAction(call:id))) { [weak self] error in
                DispatchQueue.main.async {
                    guard let self, error != nil, self.ending.remove(id) != nil else { return }
                    self.provider.reportCall(with:id,endedAt:nil,reason:.remoteEnded)
                }
            }
        } else {
            provider.reportCall(with:id,endedAt:nil,reason:reason)
        }
    }

    func providerDidReset(_ provider: CXProvider) {
        CallLog.add("iOS ended all calls")
        ending.removeAll()
        activated = false
        if let wake = provisional {
            provisional = nil
            phone?.finishPushCall(wake.callID)
        }
        guard managed else { return }
        reset()
        phone?.end()
    }

    func provider(_ provider: CXProvider, perform action: CXStartCallAction) {
        guard let phone, binding.matches(action.callUUID,phone.current), !started else { action.fail(); return }
        CallAudio.prepareSession()
        started = true
        provider.reportCall(with:action.callUUID,updated:update())
        provider.reportOutgoingCall(with:action.callUUID,startedConnectingAt:Date())
        action.fulfill()
        if phone.current.state == .active { active() }
    }

    func provider(_ provider: CXProvider, perform action: CXAnswerCallAction) {
        if let wake = provisional, wake.uuid == action.callUUID {
            guard !wake.answered else { action.fail(); return }
            CallLog.add("Answered, waiting for the call to reach this device")
            provisional?.answered = true
            // iOS hands the sound over only after this. The call is accepted when the invite is here.
            CallAudio.prepareSession()
            action.fulfill()
            return
        }
        guard let phone, binding.matches(action.callUUID,phone.current), phone.current.state == .incoming,
              !answered, !phone.busy else { action.fail(); return }
        CallLog.add("Answered")
        answered = true
        CallAudio.prepareSession()
        action.fulfill()
        phone.answerFromSystem()
    }

    func provider(_ provider: CXProvider, perform action: CXSetMutedCallAction) {
        guard let phone, binding.matches(action.callUUID,phone.current) else { action.fail(); return }
        phone.applyMute(action.isMuted)
        action.fulfill()
    }

    func provider(_ provider: CXProvider, perform action: CXEndCallAction) {
        if ending.remove(action.callUUID) != nil { action.fulfill(); return }
        if let wake = provisional, wake.uuid == action.callUUID {
            provisional = nil
            if declined.count >= 128 { declined.removeAll() }
            declined.insert(wake.callID)
            action.fulfill()
            return
        }
        guard let phone, binding.matches(action.callUUID,phone.current) else { action.fail(); return }
        reset()
        phone.hangUp()
        action.fulfill()
    }

    func provider(_ provider: CXProvider, timedOutPerforming action: CXAction) {
        guard let call = action as? CXCallAction else { return }
        if ending.remove(call.callUUID) != nil {
            provider.reportCall(with:call.callUUID,endedAt:nil,reason:.failed)
        } else if let wake = provisional, wake.uuid == call.callUUID {
            abandonWake(wake.callID)
            phone?.finishPushCall(wake.callID)
        } else if binding.uuid == call.callUUID {
            phone?.end()
        }
    }

    func provider(_ provider: CXProvider, didActivate audioSession: AVAudioSession) {
        CallLog.add("iOS handed the sound over" + (managed ? "" : ", no call yet"))
        activated = true
        activatedFor = provisional?.uuid ?? binding.uuid
        if managed { phone?.audioActivation(true) }
    }

    func provider(_ provider: CXProvider, didDeactivate audioSession: AVAudioSession) {
        CallLog.add("iOS took the sound back" + (managed ? " during the call" : ""))
        guard activated else { return }
        activated = false
        // The sound of the call before this one is no interruption of this one.
        if managed { phone?.audioActivation(false,interrupts:activatedFor == binding.uuid) }
    }
}
