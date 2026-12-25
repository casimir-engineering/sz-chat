import Compression
import Foundation

/// The parts of a ZIP file, as Office files are ones too. Everything in it was written by anyone, so each place and
/// length is checked, and all parts together only unpack to so much.
final class ZipParts {
    struct Part { let name: String; let size: Int; fileprivate let packed: Int, method: Int, at: Int }
    struct Damaged: Error {}
    private let file: Data
    private(set) var parts = [Part]()
    private var places = [String:Int]()
    private var left = 100 * 1024 * 1024
    private static let largest = 60 * 1024 * 1024

    init(_ data: Data) throws {
        // From 0, whatever it was cut from.
        file = Data(data)
        var end = file.count - 22
        let first = max(0,end - 65_535)
        while end >= first, try number(end,4) != 0x06054b50 { end -= 1 }
        guard end >= first else { throw Damaged() }
        var at = try number(end + 16,4), count = try number(end + 10,2)
        // Some programs write a second end with longer numbers, also into small files.
        if end >= 20, try number(end - 20,4) == 0x07064b50 {
            let more = try long(end - 12)
            guard try number(more,4) == 0x06064b50 else { throw Damaged() }
            count = try long(more + 32)
            at = try long(more + 48)
        }
        for _ in 0..<count {
            guard try number(at,4) == 0x02014b50 else { throw Damaged() }
            let name = try number(at + 28,2), extra = try number(at + 30,2), note = try number(at + 32,2)
            guard at + 46 + name <= file.count else { throw Damaged() }
            let bytes = file.subdata(in:at + 46..<at + 46 + name)
            // Size, packed size and place. Those that are too long for here follow the name, in this order.
            var facts = [try number(at + 24,4),try number(at + 20,4),try number(at + 42,4)]
            if facts.contains(0xffffffff) {
                var field = at + 46 + name
                let last = field + extra
                while field + 4 <= last, try number(field,2) != 1 { field += 4 + (try number(field + 2,2)) }
                field += 4
                for place in facts.indices where facts[place] == 0xffffffff && field + 8 <= last {
                    facts[place] = try long(field)
                    field += 8
                }
            }
            let part = Part(name:Written.text(bytes) ?? String(decoding:bytes,as:UTF8.self),size:facts[0],packed:facts[1],method:try number(at + 10,2),at:facts[2])
            places[part.name] = places[part.name] ?? parts.count
            parts.append(part)
            at += 46 + name + extra + note
        }
    }

    private func number(_ at: Int, _ bytes: Int) throws -> Int {
        guard at >= 0, at <= file.count - bytes else { throw Damaged() }
        return (0..<bytes).reduce(0) { $0 | Int(file[at + $1]) << (8 * $1) }
    }

    /// No place or length is larger than this, so none becomes negative or too large to add to.
    private func long(_ at: Int) throws -> Int {
        guard try number(at + 4,4) < 0x10000 else { throw Damaged() }
        return try number(at,4) | number(at + 4,4) << 32
    }

    func has(_ name: String) -> Bool { places[name] != nil }

    /// `cut`: there was more in it than is read of one file.
    func open(_ name: String) throws -> (data: Data, cut: Bool)? {
        guard let part = places[name].map({ parts[$0] }) else { return nil }
        guard try number(part.at,4) == 0x04034b50 else { throw Damaged() }
        let start = part.at + 30 + (try number(part.at + 26,2)) + (try number(part.at + 28,2))
        guard start + part.packed <= file.count else { throw Damaged() }
        let most = min(left,Self.largest)
        var found = Data(), place = start
        let end = start + part.packed
        switch part.method {
        case 0: found = file.subdata(in:start..<min(end,start + most + 1))
        case 8:
            let unpack = try InputFilter(.decompress,using:.zlib) { (count: Int) -> Data? in
                guard place < end else { return nil }
                defer { place = min(end,place + count) }
                return self.file.subdata(in:place..<min(end,place + count))
            }
            while found.count <= most, let more = try unpack.readData(ofLength:65_536), !more.isEmpty { found += more }
        default: throw Damaged()
        }
        let cut = found.count > most
        if cut { found = found.prefix(most) }
        left -= found.count
        return (found,cut)
    }
}

/// The text of Word, Excel and PowerPoint files.
enum OfficeText {
    /// There is more in the file than anyone could send.
    private struct Enough: Error {}

    /// Nil if this is something else.
    static func read(_ zip: ZipParts) throws -> Inside? {
        let out = Collected(), pack = Pack(zip:zip)
        let names = zip.parts.map(\.name)
        var stopped = false
        do {
            if zip.has("word/document.xml") {
                try pack.words("word/document.xml",out)
                for (part,title) in [("header","Header"),("footer","Footer"),("footnotes","Footnotes"),("endnotes","Endnotes"),("comments","Comments")] {
                    for name in names.filter({ $0.range(of:"^word/\(part)\\d*\\.xml$",options:.regularExpression) != nil }).sorted() {
                        try out.titled(title) { try pack.words(name,out) }
                    }
                }
            } else if zip.has("ppt/presentation.xml") {
                let places = try pack.links("ppt/presentation.xml")
                var seen = Set<String>()
                let slides = try pack.ids("ppt/presentation.xml","sldId").compactMap { places[$0] }.filter { seen.insert($0).inserted }
                for (index,slide) in slides.enumerated() {
                    try out.titled("Slide \(index + 1)",always:true) { try pack.words(slide,out) }
                    if let notes = try pack.links(slide).values.first(where:{ $0.contains("/notesSlides/") }) {
                        try out.titled("Notes for slide \(index + 1)") { try pack.words(notes,out) }
                    }
                }
            } else if zip.has("xl/workbook.xml") { try pack.sheets(out) } else { return nil }
        } catch is Enough { stopped = true }
        let text = out.text.trimmingCharacters(in:.whitespacesAndNewlines)
        if text.isEmpty { return .closed(stopped ? "Too large to be read on this \(Inside.device)." : "There is no text in this file.") }
        let more = names.contains { name in ["/media/","/charts/","/diagrams/"].contains(where:name.contains) }
        return Inside.words(text,part:more ? "Pictures and charts in it don’t go along." : "",open:stopped)
    }

    private final class Collected {
        private var bytes = [UInt8]()
        var text: String { String(decoding:bytes,as:UTF8.self) }
        var count: Int { bytes.count }

        func add(_ more: String) throws {
            guard bytes.count + more.utf8.count <= 5_000_000 else { throw Enough() }
            bytes += more.utf8
        }
        func titled(_ title: String, always: Bool = false, _ fill: () throws -> Void) throws {
            let before = bytes.count
            try add("\n\n[\(title)]\n")
            let start = bytes.count
            try fill()
            if !always, bytes[start...].allSatisfy({ $0 <= 32 }) { bytes.removeSubrange(before...) }
        }
        /// The end of a cell: what is in it stays in one line.
        func cell(_ from: Int) throws {
            let from = min(from,bytes.count)
            let inside = String(decoding:bytes[from...],as:UTF8.self).trimmingCharacters(in:.whitespacesAndNewlines).replacingOccurrences(of:"\n",with:" ")
            bytes.removeSubrange(from...)
            try add(inside + "\t")
        }
    }

    /// Reads XML piece by piece. Names come without what stands before a colon.
    private final class Reader: NSObject, XMLParserDelegate {
        var start: (String,[String:String]) throws -> Void = { _,_ in }
        var text: (String) throws -> Void = { _ in }
        var end: (String) throws -> Void = { _ in }
        private var problem: Error?

        func read(_ data: Data, cut: Bool) throws {
            let parser = XMLParser(data:data)
            parser.delegate = self
            let whole = parser.parse()
            if let problem { throw problem }
            if cut { throw Enough() }
            if !whole { throw ZipParts.Damaged() }
        }
        private func attempt(_ parser: XMLParser, _ act: () throws -> Void) {
            guard problem == nil else { return }
            do { try act() } catch { problem = error; parser.abortParsing() }
        }
        private static func local(_ name: String) -> String { name.lastIndex(of:":").map { String(name[name.index(after:$0)...]) } ?? name }

        func parser(_ parser: XMLParser, didStartElement name: String, namespaceURI: String?, qualifiedName: String?, attributes: [String:String]) {
            attempt(parser) { try start(Self.local(name),attributes) }
        }
        func parser(_ parser: XMLParser, didEndElement name: String, namespaceURI: String?, qualifiedName: String?) { attempt(parser) { try end(Self.local(name)) } }
        func parser(_ parser: XMLParser, foundCharacters found: String) { attempt(parser) { try text(found) } }
        func parser(_ parser: XMLParser, foundCDATA found: Data) { attempt(parser) { try text(String(decoding:found,as:UTF8.self)) } }
    }

    private struct Pack {
        let zip: ZipParts

        private func parse(_ name: String, _ set: (Reader) -> Void) throws {
            guard let part = try zip.open(name) else { return }
            let reader = Reader()
            set(reader)
            try reader.read(part.data,cut:part.cut)
        }

        /// Text in paragraphs and tables, as Word and PowerPoint write it.
        func words(_ name: String, _ out: Collected) throws {
            var run = 0, inside = false, cells = [Int]()
            // Older programs get a second version of some parts, with the same text.
            var twice = 0
            try parse(name) { xml in
                xml.start = { tag,_ in
                    switch tag {
                    case "Fallback": twice += 1
                    case "r", "fld": run += 1
                    case "t": inside = run > 0
                    case "tab": if run > 0 && twice == 0 { try out.add("\t") }
                    case "br", "cr": if twice == 0 { try out.add("\n") }
                    case "tc": cells.append(out.count)
                    default: break
                    }
                }
                xml.text = { if inside && twice == 0 { try out.add($0) } }
                xml.end = { tag in
                    switch tag {
                    case "Fallback": twice -= 1
                    case "r", "fld": run -= 1
                    case "t": inside = false
                    case "p": if twice == 0 { try out.add("\n") }
                    case "tc": if let from = cells.popLast() { try out.cell(from) }
                    case "tr": try out.add("\n")
                    default: break
                    }
                }
            }
        }

        /// The parts of the file that `name` points to, by the ids it uses for them.
        func links(_ name: String) throws -> [String:String] {
            var steps = name.split(separator:"/").map(String.init)
            guard let last = steps.popLast() else { return [:] }
            let folder = steps.joined(separator:"/")
            var found = [String:String]()
            try parse("\(folder)/_rels/\(last).rels") { xml in
                xml.start = { tag,has in
                    guard tag == "Relationship", has["TargetMode"] != "External" else { return }
                    let target = has["Target"] ?? ""
                    var path = [Substring]()
                    for step in (target.hasPrefix("/") ? target : folder + "/" + target).split(separator:"/") where step != "." {
                        if step == ".." { _ = path.popLast() } else { path.append(step) }
                    }
                    found[has["Id"] ?? ""] = path.joined(separator:"/")
                }
            }
            return found
        }

        private static func linked(_ has: [String:String]) -> String? { has.first { $0.key.hasSuffix(":id") }?.value }

        func ids(_ name: String, _ wanted: String) throws -> [String] {
            var found = [String]()
            try parse(name) { xml in xml.start = { tag,has in if tag == wanted, let id = Self.linked(has) { found.append(id) } } }
            return found
        }

        /// The sheets of an Excel file: a line for each row, with its number, and a tab between the cells.
        func sheets(_ out: Collected) throws {
            let shared = try strings(), days = try dated(), places = try links("xl/workbook.xml")
            var since1904 = false, sheets = [(String,String)]()
            try parse("xl/workbook.xml") { xml in
                xml.start = { tag,has in
                    if tag == "workbookPr" { since1904 = ["1","true"].contains(has["date1904"]) }
                    guard tag == "sheet", let place = Self.linked(has).flatMap({ places[$0] }) else { return }
                    sheets.append(((has["name"] ?? "") + ((has["state"] ?? "").lowercased().hasSuffix("hidden") ? " (hidden)" : ""),place))
                }
            }
            for (title,place) in sheets {
                try out.titled("Sheet \(title). Each line starts with the number of its row.",always:true) {
                    var kind = "", style = 0, column = 0, next = 0, last = -1, row = 0
                    var value = "", inside = false, filled = false
                    try parse(place) { xml in
                        xml.start = { tag,has in
                            switch tag {
                            case "row": row = has["r"].flatMap(Int.init) ?? row &+ 1; next = 0; last = -1; filled = false
                            case "c":
                                kind = has["t"] ?? ""
                                style = has["s"].flatMap(Int.init) ?? 0
                                column = Self.column(has["r"] ?? "") ?? last + 1
                                last = column
                                value = ""
                            case "v", "t": inside = true
                            default: break
                            }
                        }
                        xml.text = { if inside { value += $0 } }
                        xml.end = { tag in
                            switch tag {
                            case "v", "t": inside = false
                            case "c":
                                guard !value.isEmpty else { return }
                                if !filled { try out.add("\(row)\t"); filled = true }
                                if column > next { try out.add(String(repeating:"\t",count:column - next)) }
                                next = max(column,next)
                                let shown: String
                                switch kind {
                                case "s":
                                    let place = Int(value.trimmingCharacters(in:.whitespacesAndNewlines))
                                    shown = place.flatMap { shared.indices.contains($0) ? shared[$0] : nil } ?? value
                                case "b": shown = value == "1" ? "TRUE" : "FALSE"
                                case "", "n": shown = days.indices.contains(style) && days[style] ? Self.day(value,since1904) : value
                                default: shown = value
                                }
                                try out.add(shown.replacingOccurrences(of:"\n",with:" ").replacingOccurrences(of:"\t",with:" "))
                            case "row": if filled { try out.add("\n") }
                            default: break
                            }
                        }
                    }
                }
            }
        }

        private func strings() throws -> [String] {
            var all = [String](), kept = 0, text = "", inside = false, sound = 0
            try parse("xl/sharedStrings.xml") { xml in
                xml.start = { tag,_ in
                    switch tag {
                    case "si": text = ""
                    case "rPh": sound += 1
                    case "t": inside = sound == 0
                    default: break
                    }
                }
                xml.text = { if inside { text += $0 } }
                xml.end = { tag in
                    switch tag {
                    case "rPh": sound -= 1
                    case "t": inside = false
                    case "si":
                        kept += text.utf8.count
                        guard kept <= 10_000_000 else { throw Enough() }
                        all.append(text)
                    default: break
                    }
                }
            }
            return all
        }

        /// Which looks show a number as a day or a time.
        private func dated() throws -> [Bool] {
            var own = [Int:Bool](), all = [Bool](), cells = false
            try parse("xl/styles.xml") { xml in
                xml.start = { tag,has in
                    let id = has["numFmtId"].flatMap(Int.init)
                    switch tag {
                    case "numFmt":
                        let form = (has["formatCode"] ?? "").replacingOccurrences(of:"\"[^\"]*\"|\\\\.|\\[(?![hms]+\\])[^\\]]*\\]",with:"",options:.regularExpression)
                        own[id ?? -1] = form.prefix { $0 != ";" }.contains { "ymdhsYMDHS".contains($0) }
                    case "cellXfs": cells = true
                    case "xf":
                        guard cells else { return }
                        let id = id ?? 0
                        all.append(own[id] ?? [14...22,27...36,45...47,50...58].contains { $0.contains(id) })
                    default: break
                    }
                }
                xml.end = { if $0 == "cellXfs" { cells = false } }
            }
            return all
        }

        /// "C7" is column 2.
        private static func column(_ place: String) -> Int? {
            var number = 0
            for letter in place.utf8.prefix(while:{ (65...90).contains($0) }).prefix(4) { number = number * 26 + Int(letter) - 64 }
            return (1...16_384).contains(number) ? number - 1 : nil
        }

        private static func day(_ value: String, _ since1904: Bool) -> String {
            guard let number = Double(value.trimmingCharacters(in:.whitespacesAndNewlines)), number >= 0, number < 2_958_466 else { return value }
            let seconds = Int((number * 86_400).rounded())
            if number < 1 { return String(format:"%d:%02d:%02d",seconds / 3600,seconds / 60 % 60,seconds % 60) }
            // Days from there to 1970. Excel counts a 29 February 1900 that never was.
            let days = since1904 ? 24_107 : number < 60 ? 25_568 : 25_569
            var calendar = Calendar(identifier:.gregorian)
            calendar.timeZone = TimeZone(secondsFromGMT:0)!
            let moment = calendar.dateComponents([.year,.month,.day,.hour,.minute,.second],from:Date(timeIntervalSince1970:Double(seconds - days * 86_400)))
            let date = String(format:"%04d-%02d-%02d",moment.year ?? 0,moment.month ?? 0,moment.day ?? 0)
            guard seconds % 86_400 != 0 else { return date }
            let time = String(format:" %02d:%02d",moment.hour ?? 0,moment.minute ?? 0)
            return date + time + (moment.second ?? 0 == 0 ? "" : String(format:":%02d",moment.second ?? 0))
        }
    }
}
