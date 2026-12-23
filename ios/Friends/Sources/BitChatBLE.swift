import CoreBluetooth
import Foundation

/// Bound relay work before it reaches the app's command queue. Pending requests
/// are tied to live links; reconnecting cannot inherit an old transmission.
struct RelayAdmission {
    struct Link: Hashable {
        let peer: UUID
        let session = UUID()
    }
    private var pending = [UUID: TimeInterval]()
    private var refill: TimeInterval?
    private var credits = 16.0

    mutating func begin(now: TimeInterval) -> UUID? {
        pending = pending.filter { $0.value > now }
        credits = min(16, credits + max(0, now - (refill ?? now)) * 12)
        refill = now
        guard credits >= 1, pending.count < 8 else { return nil }
        credits -= 1
        let id = UUID()
        pending[id] = now + 2
        return id
    }

    mutating func finish(_ id: UUID, now: TimeInterval) -> Bool {
        guard let deadline = pending.removeValue(forKey: id) else { return false }
        return deadline > now
    }

    static func targets(excluding source: UUID, size: Int, candidates: [(Link, Int)]) -> [Link] {
        guard (22...512).contains(size) else { return [] }
        var seen: Set<UUID> = [source]
        var accepted = [Link]()
        for (link, mtu) in candidates where size <= mtu && seen.insert(link.peer).inserted {
            accepted.append(link)
            if accepted.count == 16 { break }
        }
        return accepted
    }
}

/// Opportunistic packet relay. The Friends helper alone decides eligibility,
/// verifies packet structure, limits TTL and accounts for every destination.
/// No peer names, keys, handshakes or public messages originate here.
@MainActor final class BitChatBLE: NSObject, @preconcurrency CBCentralManagerDelegate, @preconcurrency CBPeripheralManagerDelegate, @preconcurrency CBPeripheralDelegate {
    static let shared = BitChatBLE()
    typealias Authorize = (Data, Int, @escaping (Data?, Int) -> Void) -> Void
    private typealias Link = RelayAdmission.Link

    // BitChat mainnet GATT constants. Advertising carries no local name.
    private static let service = CBUUID(string: "F47B5E2D-4A9E-4C5A-9B3F-8E1D2C3A4B5C")
    private static let channel = CBUUID(string: "A1B2C3D4-E5F6-4A5B-8C9D-0E1F2A3B4C5D")
    private struct Route {
        let link: Link
        let peripheral: CBPeripheral
        var characteristic: CBCharacteristic?
    }
    private struct Subscriber {
        let link: Link
        let central: CBCentral
    }
    private struct Waiting {
        let bytes: Data
        let deadline: TimeInterval
    }

    private var central: CBCentralManager?
    private var server: CBPeripheralManager?
    private var service: CBMutableService?
    private var channel: CBMutableCharacteristic?
    private var routes = [UUID: Route]()
    private var subscribers = [UUID: Subscriber]()
    private var waiting = [Link: [Waiting]]()
    private var admission = RelayAdmission()
    private var authorize: Authorize?
    private var scanEvent: DispatchWorkItem?
    private var powerObserver: NSObjectProtocol?
    private var scanInterval: TimeInterval = 30
    private var clock: TimeInterval { ProcessInfo.processInfo.systemUptime }

    /// Only the existing, user-authorized Friends radio grants access.
    @MainActor func start(_ authorize: @escaping Authorize) {
        #if targetEnvironment(simulator)
        return
        #else
        guard CBManager.authorization == .allowedAlways else { stop(); return }
        guard self.authorize == nil else { return }
        self.authorize = authorize
        powerObserver = NotificationCenter.default.addObserver(forName: .NSProcessInfoPowerStateDidChange,
                                                               object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated {
                guard let self, let central = self.central, central.state == .poweredOn else { return }
                self.scanEvent?.cancel()
                if central.isScanning { central.stopScan() }
                self.scan(central)
            }
        }
        central = CBCentralManager(delegate: self, queue: .main,
                                   options: [CBCentralManagerOptionShowPowerAlertKey: false])
        server = CBPeripheralManager(delegate: self, queue: .main,
                                     options: [CBPeripheralManagerOptionShowPowerAlertKey: false])
        #endif
    }

    @MainActor func stop() {
        authorize = nil
        if let powerObserver { NotificationCenter.default.removeObserver(powerObserver) }
        powerObserver = nil
        admission = RelayAdmission()
        scanEvent?.cancel()
        scanEvent = nil
        if let central, central.state == .poweredOn {
            central.stopScan()
            for route in routes.values { central.cancelPeripheralConnection(route.peripheral) }
        }
        if let server, server.state == .poweredOn {
            server.stopAdvertising()
            if let service { server.remove(service) }
        }
        central?.delegate = nil
        server?.delegate = nil
        for route in routes.values { route.peripheral.delegate = nil }
        routes.removeAll()
        subscribers.removeAll()
        waiting.removeAll()
        scanInterval = 30
        central = nil
        server = nil
        service = nil
        channel = nil
    }

    func centralManagerDidUpdateState(_ manager: CBCentralManager) {
        guard manager === central else { return }
        scanEvent?.cancel()
        for route in routes.values { waiting[route.link] = nil }
        routes.removeAll()
        if manager.state == .poweredOn { scan(manager) }
    }

    // Short, filtered discovery windows back off while idle. Stop scanning once
    // all slots are occupied. Power saving devices advertise passively.
    private func scan(_ manager: CBCentralManager) {
        guard manager === central, manager.state == .poweredOn, routes.count < 4 else { return }
        guard !ProcessInfo.processInfo.isLowPowerModeEnabled else { return }
        manager.scanForPeripherals(withServices: [Self.service],
                                   options: [CBCentralManagerScanOptionAllowDuplicatesKey: false])
        let close = DispatchWorkItem { [weak self, weak manager] in
            guard let self, let manager, manager === self.central, manager.state == .poweredOn else { return }
            if manager.isScanning { manager.stopScan() }
            self.scheduleScan()
        }
        scanEvent = close
        DispatchQueue.main.asyncAfter(deadline: .now() + 3, execute: close)
    }

    private func scheduleScan() {
        scanEvent?.cancel()
        guard let central, central.state == .poweredOn, routes.count < 4,
              !ProcessInfo.processInfo.isLowPowerModeEnabled else { return }
        let next = DispatchWorkItem { [weak self, weak central] in
            if let central { self?.scan(central) }
        }
        scanEvent = next
        DispatchQueue.main.asyncAfter(deadline: .now() + scanInterval + Double.random(in: 0...8), execute: next)
        scanInterval = min(180, scanInterval * 2)
    }

    func centralManager(_ manager: CBCentralManager, didDiscover peer: CBPeripheral,
                        advertisementData: [String: Any], rssi: NSNumber) {
        guard manager === central, manager.isScanning, routes.count < 4, routes[peer.identifier] == nil,
              subscribers[peer.identifier] == nil, advertisementData[CBAdvertisementDataIsConnectable] as? Bool != false else { return }
        let link = Link(peer: peer.identifier)
        routes[peer.identifier] = Route(link: link, peripheral: peer)
        peer.delegate = self
        manager.connect(peer)
        if routes.count == 4 { manager.stopScan() }
        DispatchQueue.main.asyncAfter(deadline: .now() + 12) { [weak self, weak peer] in
            guard let self, let peer, let route = self.routes[link.peer],
                  route.link == link, route.characteristic == nil else { return }
            self.retire(peer)
        }
    }

    private func retire(_ peer: CBPeripheral) {
        guard let route = routes[peer.identifier], route.peripheral === peer else { return }
        waiting[route.link] = nil
        routes[peer.identifier] = nil
        peer.delegate = nil
        if central?.state == .poweredOn && peer.state != .disconnected { central?.cancelPeripheralConnection(peer) }
        if routes.count == 3, central?.isScanning == false { scheduleScan() }
    }

    func centralManager(_ manager: CBCentralManager, didConnect peer: CBPeripheral) {
        guard manager === central, routes[peer.identifier]?.peripheral === peer else { return }
        peer.discoverServices([Self.service])
    }

    func centralManager(_ manager: CBCentralManager, didFailToConnect peer: CBPeripheral, error: Error?) {
        if manager === central { retire(peer) }
    }

    func centralManager(_ manager: CBCentralManager, didDisconnectPeripheral peer: CBPeripheral, error: Error?) {
        if manager === central { retire(peer) }
    }

    func peripheral(_ peer: CBPeripheral, didDiscoverServices error: Error?) {
        guard routes[peer.identifier]?.peripheral === peer else { return }
        guard error == nil, let service = peer.services?.first(where: { $0.uuid == Self.service }) else { retire(peer); return }
        peer.discoverCharacteristics([Self.channel], for: service)
    }

    func peripheral(_ peer: CBPeripheral, didDiscoverCharacteristicsFor service: CBService, error: Error?) {
        guard routes[peer.identifier]?.peripheral === peer else { return }
        guard error == nil, service.uuid == Self.service,
              let value = service.characteristics?.first(where: { $0.uuid == Self.channel }),
              value.properties.contains([.notify, .writeWithoutResponse]) else { retire(peer); return }
        peer.setNotifyValue(true, for: value)
    }

    func peripheral(_ peer: CBPeripheral, didUpdateNotificationStateFor value: CBCharacteristic, error: Error?) {
        guard routes[peer.identifier]?.peripheral === peer, value.uuid == Self.channel else { return }
        guard error == nil && value.isNotifying else { retire(peer); return }
        routes[peer.identifier]?.characteristic = value
        scanInterval = 30
    }

    func peripheral(_ peer: CBPeripheral, didModifyServices invalidated: [CBService]) {
        if invalidated.contains(where: { $0.uuid == Self.service }) { retire(peer) }
    }

    func peripheral(_ peer: CBPeripheral, didUpdateValueFor value: CBCharacteristic, error: Error?) {
        guard error == nil, routes[peer.identifier]?.characteristic === value, let packet = value.value else { return }
        receive(packet, from: peer.identifier)
    }

    func peripheralManagerDidUpdateState(_ manager: CBPeripheralManager) {
        guard manager === server else { return }
        for subscriber in subscribers.values { waiting[subscriber.link] = nil }
        subscribers.removeAll()
        service = nil
        channel = nil
        guard manager.state == .poweredOn else { return }
        let value = CBMutableCharacteristic(type: Self.channel, properties: [.read, .notify, .write, .writeWithoutResponse],
                                            value: nil, permissions: [.readable, .writeable])
        let service = CBMutableService(type: Self.service, primary: true)
        service.characteristics = [value]
        self.service = service
        channel = value
        manager.add(service)
    }

    func peripheralManager(_ manager: CBPeripheralManager, didAdd service: CBService, error: Error?) {
        guard manager === server, manager.state == .poweredOn, error == nil, service === self.service else { return }
        manager.startAdvertising([CBAdvertisementDataServiceUUIDsKey: [Self.service]])
    }

    func peripheralManager(_ manager: CBPeripheralManager, central peer: CBCentral,
                           didSubscribeTo value: CBCharacteristic) {
        guard manager === server, value === channel, subscribers.count < 4,
              subscribers[peer.identifier] == nil else { return }
        subscribers[peer.identifier] = Subscriber(link: Link(peer: peer.identifier), central: peer)
    }

    func peripheralManager(_ manager: CBPeripheralManager, central peer: CBCentral,
                           didUnsubscribeFrom value: CBCharacteristic) {
        guard manager === server, value === channel, let subscriber = subscribers[peer.identifier] else { return }
        waiting[subscriber.link] = nil
        subscribers[peer.identifier] = nil
    }

    func peripheralManager(_ manager: CBPeripheralManager, didReceiveRead request: CBATTRequest) {
        guard manager === server, request.characteristic === channel, request.offset == 0 else {
            manager.respond(to: request, withResult: .invalidOffset)
            return
        }
        // No readable profile, packet buffer or relay history.
        request.value = Data()
        manager.respond(to: request, withResult: .success)
    }

    func peripheralManager(_ manager: CBPeripheralManager, didReceiveWrite requests: [CBATTRequest]) {
        guard let first = requests.first else { return }
        guard manager === server, requests.count <= 16,
              requests.allSatisfy({ $0.characteristic === channel && $0.offset == 0
                    && subscribers[$0.central.identifier] != nil && (22...512).contains($0.value?.count ?? 0) }) else {
            manager.respond(to: first, withResult: .requestNotSupported)
            return
        }
        // One response per ATT transaction. Forward complete packets only.
        manager.respond(to: first, withResult: .success)
        for request in requests {
            if let bytes = request.value { receive(bytes, from: request.central.identifier) }
        }
    }

    private func receive(_ packet: Data, from sender: UUID) {
        guard let authorize, (22...512).contains(packet.count) else { return }
        var candidates = routes.values.compactMap { route -> (Link, Int)? in
            guard route.characteristic != nil, route.peripheral.state == .connected else { return nil }
            return (route.link, route.peripheral.maximumWriteValueLength(for: .withoutResponse))
        }
        candidates += subscribers.values.map { ($0.link, $0.central.maximumUpdateValueLength) }
        let targets = RelayAdmission.targets(excluding: sender, size: packet.count, candidates: candidates)
        guard !targets.isEmpty, let token = admission.begin(now: clock) else { return }
        let size = packet.count
        authorize(packet, targets.count) { [weak self] data, delay in
            DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(max(0, min(1000, delay)))) { [weak self] in
                guard let self, self.admission.finish(token, now: self.clock), let data, data.count == size else { return }
                for link in targets { self.enqueue(data, for: link) }
            }
        }
    }

    private func enqueue(_ data: Data, for link: Link) {
        guard routes[link.peer]?.link == link || subscribers[link.peer]?.link == link else { return }
        let now = clock
        waiting[link]?.removeAll { $0.deadline <= now }
        guard (waiting[link]?.count ?? 0) < 8 else { return }
        waiting[link, default: []].append(Waiting(bytes: data, deadline: clock + 1))
        flush(link)
    }

    private func flush(_ link: Link) {
        while let next = waiting[link]?.first {
            if next.deadline > clock {
                if let route = routes[link.peer], route.link == link, let value = route.characteristic,
                   route.peripheral.state == .connected {
                    guard route.peripheral.canSendWriteWithoutResponse else { return }
                    if next.bytes.count <= route.peripheral.maximumWriteValueLength(for: .withoutResponse) {
                        route.peripheral.writeValue(next.bytes, for: value, type: .withoutResponse)
                    }
                } else if let subscriber = subscribers[link.peer], subscriber.link == link, let channel,
                          let server, server.state == .poweredOn, next.bytes.count <= subscriber.central.maximumUpdateValueLength {
                    guard server.updateValue(next.bytes, for: channel, onSubscribedCentrals: [subscriber.central]) else { return }
                }
            }
            waiting[link]?.removeFirst()
        }
        waiting[link] = nil
    }

    func peripheralIsReady(toSendWriteWithoutResponse peer: CBPeripheral) {
        if let route = routes[peer.identifier], route.peripheral === peer { flush(route.link) }
    }

    func peripheralManagerIsReady(toUpdateSubscribers manager: CBPeripheralManager) {
        guard manager === server else { return }
        for subscriber in subscribers.values { flush(subscriber.link) }
    }
}
