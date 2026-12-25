import Foundation

/// Told to the model, so that it can correct its call. Never shown to the person.
struct ToolFailure: Error {
    let text: String
    init(_ text: String) { self.text = text }
}

extension String {
    /// In one line.
    var line: String { split(whereSeparator:\.isWhitespace).joined(separator:" ") }
}

/// A value a tool takes. In the table it stands as `type|description`, and a name ending in ? may be left out.
struct ToolField {
    let name: String
    let optional: Bool
    let type: String
    let about: String
    let choices: [String]
    let range: ClosedRange<Int>?

    init(_ key: String, _ spec: String) {
        optional = key.hasSuffix("?")
        name = optional ? String(key.dropLast()) : key
        let parts = spec.split(separator:"|",maxSplits:1,omittingEmptySubsequences:false)
        about = parts.count > 1 ? String(parts[1]) : ""
        let form = parts[0].split(separator:":",maxSplits:1)
        type = String(form[0])
        let detail = form.count > 1 ? String(form[1]) : ""
        choices = type == "one" ? detail.components(separatedBy:",") : []
        let ends = detail.split(separator:"-").compactMap { Int($0) }
        range = type == "int" && ends.count == 2 ? ends[0]...ends[1] : nil
    }

    var schema: JSON {
        var row = JSON()
        switch type {
        case "chats","lines","plan": row["type"] = "array"
        case "int": row["type"] = "integer"
        case "on": row["type"] = "boolean"
        default: row["type"] = "string"
        }
        if type == "chats" || type == "lines" { row["items"] = ["type":"string"] }
        if type == "plan" {
            let fields: JSON = ["name":["type":"string","description":"Name of the folder"],
                                "in":["type":"string","description":"Name of the folder it goes into, from this plan or already there. Leave out for the top level"],
                                "chats":["type":"array","items":["type":"string"],"description":"Chats that go into it (references such as c3)"]]
            row["items"] = ["type":"object","properties":fields,"required":["name"],"additionalProperties":false] as JSON
        }
        if !choices.isEmpty { row["enum"] = choices }
        if let range { row["minimum"] = range.lowerBound; row["maximum"] = range.upperBound }
        let forms = ["chat":" (a reference such as c3)","chats":" (references such as c3)","message":" (a reference such as m7)","folder":" (its name)"]
        row["description"] = (about.isEmpty ? name : about) + (forms[type] ?? "")
        return row
    }

    static func isSwitch(_ raw: Any) -> Bool { (raw as? NSNumber).map { CFGetTypeID($0) == CFBooleanGetTypeID() } ?? false }

    /// The value in its proper type. Models write numbers and switches as text now and then.
    func read(_ raw: Any) throws -> Any {
        switch type {
        case "int":
            let number = Self.isSwitch(raw) ? nil : (raw as? NSNumber)?.doubleValue ?? (raw as? String).flatMap { Double($0.trimmingCharacters(in:.whitespaces)) }
            if let number, number.rounded() == number, abs(number) < 1e9, range?.contains(Int(number)) != false { return Int(number) }
        case "on":
            if Self.isSwitch(raw), let on = raw as? Bool { return on }
            switch (raw as? String)?.trimmingCharacters(in:.whitespaces).lowercased() {
            case "true","on","yes": return true
            case "false","off","no": return false
            default: break
            }
        case "one":
            if let text = (raw as? String)?.trimmingCharacters(in:.whitespaces).lowercased(),
               let found = choices.first(where:{ $0.lowercased() == text }) { return found }
        case "plan": if let plan = try PlannedFolder.read(raw) { return plan }
        case "lines":
            if let list = raw as? [Any] {
                var seen = Set<String>()
                return list.map { String("\($0)".line.prefix(200)) }.filter { !$0.isEmpty && seen.insert($0).inserted }
            }
        case "chats":
            var seen = Set<String>()
            if let list = raw as? [Any] {
                return try list.map { one -> String in
                    guard let text = one as? String else { throw ToolFailure("\(name) must hold references.") }
                    return text
                }.filter { seen.insert($0).inserted }
            }
            if let text = raw as? String { return text.split { ", ".contains($0) }.map(String.init).filter { seen.insert($0).inserted } }
        default:
            if let text = raw as? String, !text.contains("\0"), text.count <= (type == "text" ? 32_000 : 2000) {
                let value = type == "text" ? text.trimmingCharacters(in:.whitespacesAndNewlines) : text.line
                if !value.isEmpty || optional { return value }
            }
        }
        let form = range.map { "a whole number from \($0.lowerBound) to \($0.upperBound)." }
            ?? (choices.isEmpty ? type == "on" ? "true or false." : "given as text." : "one of: \(choices.joined(separator:", ")).")
        throw ToolFailure("\(name) must be " + form)
    }
}

/// What a call was given, each value in its proper type.
typealias Given = [String: Any]

struct ToolSpec {
    /// What a call does: look, change something that can be undone, ask first, or show a page afterwards.
    enum Kind: String { case look, undo, ask, open }
    let name: String
    let kind: Kind
    private(set) var about: String
    /// Listed only once the model asks for this group. Empty: always.
    let group: String
    /// What "Always allow this" stands for, after "lets me". Empty where it isn’t offered.
    let always: String
    /// What the person can turn off to take it away. Empty: always there.
    let ability: String
    private(set) var fields: [ToolField]
    /// What it does without the web. Empty: the same.
    private let offline: String

    init(_ row: JSON) {
        name = row.text("name")
        kind = Kind(rawValue:row.text("kind")) ?? .ask
        about = row.text("about")
        group = row.text("group")
        always = row.text("always")
        ability = row.text("switch")
        offline = row.text("about_offline")
        fields = row.object("takes").map { ToolField($0.key,$0.value as? String ?? "line") }
            .sorted { $0.optional == $1.optional ? $0.name < $1.name : !$0.optional }
    }

    var withoutWeb: ToolSpec {
        var tool = self
        guard !offline.isEmpty else { return tool }
        tool.about = offline
        tool.fields.removeAll { ["website","search","address"].contains($0.name) }
        return tool
    }

    var schema: JSON {
        let form: JSON = ["type":"object","properties":Dictionary(uniqueKeysWithValues:fields.map { ($0.name,$0.schema) }),
                          "required":fields.filter { !$0.optional }.map(\.name),"additionalProperties":false]
        return ["type":"function","function":["name":name,"description":about,"parameters":form] as JSON]
    }

    func read(_ arguments: String) throws -> Given {
        let text = arguments.trimmingCharacters(in:.whitespacesAndNewlines).nonempty ?? "{}"
        guard let given = (try? JSONSerialization.jsonObject(with:Data(text.utf8))) as? JSON else {
            throw ToolFailure("The arguments aren’t valid JSON." + (text.count > 4000 ? " They may have been cut off. Do it in smaller parts." : ""))
        }
        if let odd = given.keys.first(where:{ key in !fields.contains { $0.name == key } }) {
            throw ToolFailure("\(name) has no field \(odd). It has: \(fields.map(\.name).joined(separator:", ")).")
        }
        var result = Given()
        for field in fields {
            guard let raw = given[field.name], !(raw is NSNull), !(field.optional && raw as? String == "") else {
                if !field.optional { throw ToolFailure("\(field.name) is missing.") }
                continue
            }
            result[field.name] = try field.read(raw)
        }
        return result
    }
}

struct SettingSpec {
    let name: String
    let label: String
    let field: ToolField

    init(_ row: JSON) {
        name = row.text("name")
        label = row.text("label")
        field = ToolField("value",row.text("value"))
    }
    var values: String { field.type == "on" ? "on or off" : field.range.map { "\($0.lowerBound) to \($0.upperBound)" } ?? field.about.nonempty ?? field.choices.joined(separator:", ") }
}

/// The table of all tools. Its form is the same on every platform.
struct ToolBox {
    let instructions: String
    var tools: [ToolSpec]
    let settings: [SettingSpec]
    /// What the groups of further tools are for.
    var groups: [String: String]

    static let shared: ToolBox? = Bundle.main.url(forResource:"assistant-tools",withExtension:"json")
        .flatMap { try? Data(contentsOf:$0) }.flatMap { try? JSONSerialization.jsonObject(with:$0) as? JSON }.map(ToolBox.init)

    private init(_ source: JSON) {
        instructions = source.text("instructions")
        tools = source.rows("tools").map(ToolSpec.init)
        groups = source.object("groups").compactMapValues { $0 as? String }
        settings = source.rows("settings").map(SettingSpec.init)
    }

    /// What the model is told about now: the basic ones and those of the groups it opened.
    func offered(_ open: Set<String>) -> [JSON] {
        tools.filter { $0.group.isEmpty || open.contains($0.group) }.map { tool in
            guard tool.name == "more_tools" else { return tool.schema }
            var row = tool.schema, call = row.object("function")
            call["description"] = tool.about + " " + groups.sorted { $0.key < $1.key }.map { "\($0.key): \($0.value)" }.joined(separator:"; ") + "."
            // Only the groups that have something left.
            var form = call.object("parameters"), all = form.object("properties"), group = all.object("group")
            group["enum"] = groups.keys.sorted()
            all["group"] = group
            form["properties"] = all
            call["parameters"] = form
            row["function"] = call
            return row
        }
    }

    func named(_ name: String) -> ToolSpec? { tools.first { $0.name == name } }
}
