import AppKit

@objc(SZMacMesh)
@MainActor public final class MacMesh: NSObject {
    private static var active: NSObjectProtocol?

    @objc(start:) public static func start(_ inspect: @escaping (Data, Int, @escaping (Data?, Int) -> Void) -> Void) {
        let authorize: BitChatBLE.Authorize = { packet, fanout, completion in
            DispatchQueue.main.async {
                inspect(packet, fanout, completion)
            }
        }
        BitChatBLE.shared.start(authorize)
        active = NotificationCenter.default.addObserver(
            forName: NSApplication.didBecomeActiveNotification, object: nil, queue: .main
        ) { _ in
            MainActor.assumeIsolated {
                BitChatBLE.shared.start(authorize)
            }
        }
    }

    @objc public static func stop() {
        if let active { NotificationCenter.default.removeObserver(active) }
        active = nil
        BitChatBLE.shared.stop()
    }
}
