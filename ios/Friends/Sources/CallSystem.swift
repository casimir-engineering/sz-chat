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
    private var pendingAnswer: CXAnswerCallAction?
    private var started = false
    private var connected = false
    private(set) var activated = false
    var managed: Bool { binding.uuid != nil }

    init(_ owner: DirectCalls) {
        phone = owner
        let config = CXProviderConfiguration()
        config.maximumCallsPerCallGroup = 1
        config.maximumCallGroups = 1
        config.includesCallsInRecents = false
        config.supportedHandleTypes = [.generic]
        config.supportsVideo = false
        provider = CXProvider(configuration:config)
        super.init()
        provider.setDelegate(self,queue:.main)
    }

    private func update() -> CXCallUpdate {
        let update = CXCallUpdate()
        update.remoteHandle = CXHandle(type:.generic,value:"SZ Chat")
        update.localizedCallerName = phone?.current.conference == true ? "Group call" : "Voice call"
        update.supportsDTMF = false
        update.supportsHolding = false
        update.supportsGrouping = false
        update.supportsUngrouping = false
        return update
    }

    func register(_ call: CallState) {
        guard let id = binding.register(call) else { return }
        if call.state == .incoming {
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
            request(action) { [weak self] in self?.reset() }
        }
    }

    func active() {
        pendingAnswer?.fulfill()
        pendingAnswer = nil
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
        pendingAnswer?.fail()
        pendingAnswer = nil
        binding = CallBinding()
        started = false
        connected = false
        activated = false
    }

    func finish(local: Bool, unanswered: Bool) {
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
            provider.reportCall(with:id,endedAt:nil,reason:unanswered ? .unanswered : .remoteEnded)
        }
    }

    func providerDidReset(_ provider: CXProvider) {
        ending.removeAll()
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
        guard let phone, binding.matches(action.callUUID,phone.current), phone.current.state == .incoming,
              pendingAnswer == nil, !phone.busy else { action.fail(); return }
        pendingAnswer = action
        CallAudio.prepareSession()
        phone.answerFromSystem()
    }

    func provider(_ provider: CXProvider, perform action: CXSetMutedCallAction) {
        guard let phone, binding.matches(action.callUUID,phone.current) else { action.fail(); return }
        phone.applyMute(action.isMuted)
        action.fulfill()
    }

    func provider(_ provider: CXProvider, perform action: CXEndCallAction) {
        if ending.remove(action.callUUID) != nil { action.fulfill(); return }
        guard let phone, binding.matches(action.callUUID,phone.current) else { action.fail(); return }
        reset()
        phone.end()
        action.fulfill()
    }

    func provider(_ provider: CXProvider, timedOutPerforming action: CXAction) {
        guard let call = action as? CXCallAction else { return }
        if ending.remove(call.callUUID) != nil {
            provider.reportCall(with:call.callUUID,endedAt:nil,reason:.failed)
        } else if binding.uuid == call.callUUID {
            if action === pendingAnswer { pendingAnswer = nil }
            phone?.end()
        }
    }

    func provider(_ provider: CXProvider, didActivate audioSession: AVAudioSession) {
        guard managed else { return }
        activated = true
        phone?.audioActivation(true)
    }

    func provider(_ provider: CXProvider, didDeactivate audioSession: AVAudioSession) {
        guard managed && activated else { return }
        activated = false
        phone?.audioActivation(false)
    }
}
