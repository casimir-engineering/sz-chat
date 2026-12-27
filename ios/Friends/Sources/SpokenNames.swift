import Foundation

/// Finds Chinese names by how they are spoken, the same as the library's `names.rs`: "zhangsan", "zs" and "zhangs"
/// find 张三.
enum SpokenNames {
    private static let lock = NSLock()
    /// Every character with its readings.
    nonisolated(unsafe) private static var table: [UInt32:[[UInt32]]] = [:]

    /// Once per start. Until then, and with a library that doesn't know it, names are found as they are written.
    static func load() {
        guard lock.withLock({ table.isEmpty }) else { return }
        Friends.shared.call("name_readings",[:],showResultMessage:false,failure:{ _ in }) { answer in
            let lines = answer.text("readings")
            Task.detached(priority:.utility) {
                let read = read(lines)
                lock.withLock { table = read }
            }
        }
    }

    /// Lines such as "zeng,ceng:曾".
    private static func read(_ lines: String) -> [UInt32:[[UInt32]]] {
        var all = [UInt32:[[UInt32]]](minimumCapacity:42_000)
        for line in lines.split(separator:"\n") {
            guard let end = line.firstIndex(of:":") else { continue }
            let said = line[..<end].split(separator:",").map { $0.unicodeScalars.map(\.value) }
            for sign in line[line.index(after:end)...].unicodeScalars { all[sign.value] = said }
        }
        return all
    }

    private static func apostrophe(_ sign: UInt32) -> Bool { sign == 0x27 || sign == 0x2019 }

    /// Whether `word`, one typed word after `PickMatch.fold`, is how a part of `entry`, folded too, is spoken.
    static func find(_ word: Substring, _ entry: String) -> Bool {
        let signs = Array(entry.unicodeScalars).filter { !apostrophe($0.value) }
        guard signs.contains(where:{ $0.value >= 0x3007 }) else { return false }
        let typed = word.unicodeScalars.map(\.value).filter { !apostrophe($0) }
        guard (1...60).contains(typed.count), typed.contains(where:{ (0x61...0x7A).contains($0) }) else { return false }
        let table = lock.withLock { Self.table }
        let said = signs.map { table[$0.value] }
        guard said.contains(where:{ $0 != nil }) else { return false }
        let letter = signs.map { $0.properties.isAlphabetic || $0.properties.numericType != nil }
        let plain = signs.map(\.value)
        return signs.indices.contains { from($0,typed,plain,said,letter) }
    }

    /// How far `typed` goes with `part` from `at` on: to the end of either. Nowhere: 0.
    private static func step(_ typed: [UInt32], _ at: Int, _ part: ArraySlice<UInt32>, spoken: Bool) -> UInt64 {
        var to = at
        for sign in part {
            if to == typed.count { break }
            if typed[to] != sign && !(spoken && sign == 0x76 && typed[to] == 0x75) { return 0 }
            to += 1
        }
        return to > at ? 1 << UInt64(to) : 0
    }

    private static func from(_ first: Int, _ typed: [UInt32], _ signs: [UInt32], _ said: [[[UInt32]]?], _ letter: [Bool]) -> Bool {
        // The places in the word up to which the characters so far may have come, as bits.
        var reached: UInt64 = 1
        var chinese = false
        for n in first..<signs.count {
            var next: UInt64 = 0
            for at in typed.indices where reached >> UInt64(at) & 1 == 1 {
                next |= step(typed,at,[signs[n]],spoken:false)
                for one in said[n] ?? [] {
                    next |= step(typed,at,one[...],spoken:true) | step(typed,at,one.prefix(1),spoken:true)
                    if one.count > 1, one[1] == 0x68 { next |= step(typed,at,one.prefix(2),spoken:true) }
                }
            }
            if next >> UInt64(typed.count) & 1 == 1 { return true }
            // What stands between two characters or beside one: 张 三, 李·John.
            let after = (n + 1..<signs.count).first { said[$0] != nil || letter[$0] }
            if n > first, !letter[n], said[n] == nil, chinese || after.map({ said[$0] != nil }) == true { next |= reached }
            else { chinese = said[n] != nil }
            if next == 0 { return false }
            reached = next
        }
        return false
    }
}
