import Foundation
import Network

/// What only this phone can say about its way to the computer. The library tries the way itself.
@MainActor final class PhoneNetwork: ObservableObject {
    /// Nil until iOS has said it.
    @Published private(set) var wifi: Bool?
    private var vpn = false
    /// Since when iOS keeps this app from looking around in the home network.
    private var deniedSince: Date?
    private var tasks: [Task<Void,Never>] = []
    private var browser: NWBrowser?

    func start(asks: Bool) {
        if tasks.isEmpty {
            tasks = [Task { [weak self] in
                for await path in NWPathMonitor(requiredInterfaceType:.wifi) {
                    guard let self, !Task.isCancelled else { return }
                    let on = path.status == .satisfied
                    if self.wifi != on { self.wifi = on }
                }
            }, Task { [weak self] in
                for await path in NWPathMonitor() {
                    guard let self, !Task.isCancelled else { return }
                    self.vpn = path.availableInterfaces.contains { one in ["utun","ipsec","ppp","tun"].contains(where:one.name.hasPrefix) }
                }
            }]
        }
        if asks && browser == nil { look() }
    }

    func stop() {
        tasks.forEach { $0.cancel() }
        tasks = []
        stopLooking()
        deniedSince = nil
    }

    func stopLooking() {
        browser?.stateUpdateHandler = nil
        browser?.cancel()
        browser = nil
    }

    /// Back from the settings: whether it is allowed now shows only to a new look. Until that says so, it stays refused.
    func lookAgain() {
        guard browser != nil, deniedSince != nil else { return }
        stopLooking()
        look()
    }

    /// iOS has no question for whether it allows this. Looking for SZ Chat on other devices shows it.
    private func look() {
        let browser = NWBrowser(for:.bonjour(type:"_szfriends._tcp",domain:nil),using:.tcp)
        browser.stateUpdateHandler = { [weak self] state in
            MainActor.assumeIsolated {
                // -65570: the person refused it (kDNSServiceErr_PolicyDenied).
                if case .waiting(.dns(-65570)) = state { self?.deniedSince = self?.deniedSince ?? Date() } else { self?.deniedSince = nil }
            }
        }
        browser.start(queue:.main)
        self.browser = browser
    }

    /// `active`: no question of iOS is over the app, as before the answer it counts as refused too.
    func facts(active: Bool) -> JSON {
        var facts: JSON = [:]
        if let wifi { facts["wifi"] = wifi }
        // Not every VPN shows itself, so its absence can’t be told.
        if vpn { facts["vpn"] = true }
        if !active { deniedSince = deniedSince.map { _ in Date() } }
        if let deniedSince, Date().timeIntervalSince(deniedSince) > 3 { facts["may_look"] = false }
        return facts
    }
}
