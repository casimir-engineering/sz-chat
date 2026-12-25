// The Wi-Fi Direct boost on iOS (ADR 0019; the core's side is szfriends-helper's nearby/direct_wifi.rs, bridged in
// tauri/src/nearby.rs). An iPhone cannot host a link; it joins the one a friend's Android phone hosts, as an ordinary
// WPA2 network, with NEHotspotConfiguration (joinOnce), which shows the system's own "Wants to Join Wi-Fi Network"
// prompt every time. Leaving it is removing that configuration, after which iOS goes back to the network it was on
// by itself. Needs the Hotspot Configuration entitlement (com.apple.developer.networking.HotspotConfiguration) in the
// app's profile. Never reads the current network's name (that needs location): the question says "your Wi-Fi".

import Foundation
import Network
import NetworkExtension

final class DirectWifi {
  private let monitor = NWPathMonitor()
  private let queue = DispatchQueue(label: "szfriends.direct-wifi")
  private var path: Network.NWPath?

  init() {
    monitor.pathUpdateHandler = { [weak self] path in self?.path = path }
    monitor.start(queue: queue)
  }

  /// On Wi-Fi, on mobile data, on a cable, as the system's path monitor says (no traffic of ours).
  func connectivity() -> (onWifi: Bool, mobile: Bool, wired: Bool) {
    let path = queue.sync { self.path ?? monitor.currentPath }
    // AWDL is not a Wi-Fi network of the phone's own.
    let own = path.availableInterfaces.filter { !$0.name.hasPrefix("awdl") && !$0.name.hasPrefix("llw") }
    let interfaces = own.map(\.type)
    return (interfaces.contains(.wifi), interfaces.contains(.cellular), interfaces.contains(.wiredEthernet))
  }

  /// The route planner's status (ADR 0027 § 1), what the path monitor says without traffic of ours: the networks, a
  /// metered path, low power, and a VPN when a tunnel interface (utun, ipsec, ppp) is among the path's, full when
  /// the path prefers it. Whether a VPN keeps the app off the LAN is not said here, so it is left out.
  func routeStatus() -> [String: Any] {
    let path = queue.sync { self.path ?? monitor.currentPath }
    let own = path.availableInterfaces.filter { !$0.name.hasPrefix("awdl") && !$0.name.hasPrefix("llw") }
    let types = own.map(\.type)
    var out: [String: Any] = [
      "wifi": types.contains(.wifi), "cellular": types.contains(.cellular),
      "ethernet": types.contains(.wiredEthernet), "validated": path.status == .satisfied,
      "metered": path.isExpensive, "limited": path.isConstrained, "lowPower": ProcessInfo.processInfo.isLowPowerModeEnabled,
    ]
    let tunnels = own.filter { i in ["utun", "ipsec", "ppp"].contains { i.name.hasPrefix($0) } }
    if !tunnels.isEmpty {
      let full = own.first.map { first in tunnels.contains { $0.name == first.name } } ?? false
      out["vpn"] = ["kind": full ? "full" : "split", "interfaces": tunnels.map(\.name).joined(separator: ",")]
    }
    return out
  }

  func online() -> Bool {
    let path = queue.sync { self.path ?? monitor.currentPath }
    return path.status == .satisfied
  }

  /// Joins `network` once (the system asks the person); whether it is on it now.
  func join(network: String, passphrase: String, done: @escaping (Bool) -> Void) {
    let configuration = NEHotspotConfiguration(ssid: network, passphrase: passphrase, isWEP: false)
    configuration.joinOnce = true
    NEHotspotConfigurationManager.shared.apply(configuration) { error in
      guard let error = error as NSError? else { return done(true) }
      done(error.domain == NEHotspotConfigurationErrorDomain
        && error.code == NEHotspotConfigurationError.alreadyAssociated.rawValue)
    }
  }

  /// Leaves `joined`: iOS then rejoins the network it was on by itself.
  func leave(joined: String, done: @escaping (Bool) -> Void) {
    NEHotspotConfigurationManager.shared.removeConfiguration(forSSID: joined)
    // Give the system a moment to move back before the core checks it is online again.
    DispatchQueue.main.asyncAfter(deadline: .now() + 2) { done(true) }
  }
}
