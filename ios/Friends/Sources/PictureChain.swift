/// Pictures build on the one before. One that arrives while the last is still
/// being decoded waits its turn, a few at most; losing one means asking for a whole picture.
struct PictureChain {
    private static let limit = 8
    private(set) var needsKey = true
    private var waiting: [VideoPacket] = []
    private var busy = false

    mutating func add(_ packet: VideoPacket) {
        if packet.key {
            waiting = [packet]
            needsKey = false
        } else if !needsKey {
            guard waiting.count < Self.limit else {
                waiting = []
                needsKey = true
                return
            }
            waiting.append(packet)
        }
    }

    mutating func next() -> VideoPacket? {
        guard !busy, !waiting.isEmpty else { return nil }
        busy = true
        return waiting.removeFirst()
    }

    mutating func finished(_ decoded: Bool) {
        busy = false
        guard !decoded else { return }
        if waiting.first?.key != true { waiting = [] }
        needsKey = waiting.isEmpty
    }
}
