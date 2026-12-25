import CoreText
import SwiftUI

extension Text {
    /// The name of a person, group or chat. Signs that this phone could only draw as a box are left out, such as an emoji
    /// newer than its fonts. On the screen only: what is kept, sent and looked for stays as it is.
    init(name: String) { self.init(verbatim:NameSigns.legible(name)) }
}

enum NameSigns {
    private static let known = NSCache<NSString,NSString>()
    private static let pen = CTFontCreateUIFontForLanguage(.system,17,nil) ?? CTFontCreateWithName("Helvetica" as CFString,17,nil)

    static func legible(_ name: String) -> String {
        guard name.unicodeScalars.contains(where:doubtful) else { return name }
        if let done = known.object(forKey:name as NSString) { return done as String }
        let kept = without(name)
        known.setObject(kept as NSString,forKey:name as NSString)
        return kept
    }

    /// Symbols, emoji and what only some makers' own fonts have.
    private static func doubtful(_ sign: Unicode.Scalar) -> Bool { (0x2190...0x2BFF).contains(sign.value) || (0xE000...0xF8FF).contains(sign.value) || sign.value > 0xFFFF }

    /// Letters always stay, and so does a name that would have nothing left.
    private static func without(_ name: String) -> String {
        var kept = ""
        for sign in name {
            let parts = sign.unicodeScalars
            guard parts.contains(where:missing) else { kept.append(sign); continue }
            // Joined of several: without its first part the rest, such as a skin tone, means nothing.
            if let first = parts.first, !missing(first) { kept.unicodeScalars.append(contentsOf:parts.filter { !joins($0) && !missing($0) }) }
        }
        let trimmed = kept.trimmingCharacters(in:.whitespacesAndNewlines)
        return kept == name || trimmed.isEmpty ? name : trimmed
    }

    private static func joins(_ sign: Unicode.Scalar) -> Bool { sign.value == 0x200D || sign.value == 0xFE0E || sign.value == 0xFE0F }

    private static func missing(_ sign: Unicode.Scalar) -> Bool {
        guard !joins(sign), doubtful(sign), [.privateUse,.unassigned,.otherSymbol,.modifierSymbol].contains(sign.properties.generalCategory) else { return false }
        let text = String(sign) as NSString
        let font = CTFontCreateForString(pen,text,CFRange(location:0,length:text.length))
        return (CTFontCopyPostScriptName(font) as String).contains("LastResort")
    }
}
