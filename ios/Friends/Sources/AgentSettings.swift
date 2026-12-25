import Foundation

/// The settings the Assistant can change, read and set as the pages in Settings do. Each value as text, as in the table.
@MainActor struct AgentSettings {
    let core: Friends
    private var local: UserDefaults { .standard }
    private static let switches = ["message_sounds":"messageSounds","ring_while_locked":"backgroundCallRinging","screen_text_priority":"screenTextPriority",
                                   "pattern":ChatLook.pattern,"feedback_button":"feedbackButton"]
    private static let sizes: [String:(key: String, usual: Double)] = ["text_size":(ChatLook.size,17),"corners":(ChatLook.corners,16)]
    private static let relay: [String:(key: String, usual: Int)] = ["relay_hops":("hops",4),"relay_picture_limit":("picture_kib",64),"relay_hourly_limit":("budget_kib_hour",1024)]
    private static let passing = ["relay_messages":"friends","relay_bitchat":"bitchat"]

    /// Nil where this phone or its library doesn't have it.
    func value(_ name: String) -> String? {
        func word(_ on: Bool) -> String { on ? "on" : "off" }
        if let key = Self.switches[name] {
            if name == "feedback_button" && !core.supportsFeedback { return nil }
            return word(local.object(forKey:key) == nil || local.bool(forKey:key))
        }
        if let size = Self.sizes[name] { return String(Int(local.object(forKey:size.key) as? Double ?? size.usual)) }
        let mesh = core.settings.object("mesh")
        if let key = Self.passing[name] { return core.supportsMesh ? word(mesh.flag(key)) : nil }
        if let limit = Self.relay[name] { return core.supportsMesh ? String(mesh[limit.key] as? Int ?? limit.usual) : nil }
        switch name {
        case "theme": return (local.string(forKey:"appearance") ?? Appearance.system.rawValue).lowercased()
        case "sunset_city": return local.string(forKey:ChatLook.city)?.nonempty ?? "auto"
        case "notifications":
            let notice = core.settings.object("notifications")
            return notice.isEmpty ? nil : word(notice.object("enabled").flag("value"))
        case "translation_language":
            let state = Translation.shared.state, known = state["languages"] as? [String] ?? []
            return core.translatesSingle && !known.isEmpty ? state.text("to").nonempty ?? Translation.own(known) : nil
        default: return nil
        }
    }

    /// As it is kept, or a failure that says what is possible.
    func checked(_ spec: SettingSpec, _ raw: String) throws -> String {
        let read = try spec.field.read(raw)
        let text = ToolField.isSwitch(read) ? (read as? Bool == true ? "on" : "off") : (read as? Int).map(String.init) ?? read as? String ?? ""
        switch spec.name {
        case "sunset_city":
            if ["auto","automatic"].contains(text.lowercased()) { return "auto" }
            guard let city = City.places.first(where:{ $0.name.caseInsensitiveCompare(text) == .orderedSame }) else {
                throw ToolFailure("This city isn’t in the list. Try a larger one near it with its English name, or auto.")
            }
            return city.name
        case "translation_language":
            let known = Translation.shared.state["languages"] as? [String] ?? []
            guard let language = known.first(where:{ $0.caseInsensitiveCompare(text) == .orderedSame }) else { throw ToolFailure("There are: \(known.joined(separator:", ")).") }
            return language
        default: return text
        }
    }

    func set(_ name: String, _ value: String) async throws {
        if let key = Self.switches[name] {
            local.set(value == "on",forKey:key)
            if name == "ring_while_locked" || name == "message_sounds" { PushWake.shared.sync() }
        } else if let size = Self.sizes[name] { local.set(Double(value) ?? size.usual,forKey:size.key) }
        else if let key = Self.passing[name] { try await relay(key,value == "on") }
        else if let limit = Self.relay[name] { try await relay(limit.key,Int(value) ?? limit.usual) }
        else {
            switch name {
            case "theme": local.set(value.capitalized,forKey:"appearance")
            case "sunset_city": local.set(value == "auto" ? "" : value,forKey:ChatLook.city)
            case "notifications": _ = try await core.ask("set_notifications",["enabled":value == "on","preview":false])
            case "translation_language":
                let done = await withCheckedContinuation { next in Translation.shared.set(["to":value]) { next.resume(returning:$0) } }
                if !done { throw ToolFailure("The language couldn’t be changed.") }
            default: throw ToolFailure("There is no setting \(name).")
            }
        }
    }

    private func relay(_ key: String, _ value: Any) async throws {
        core.setRelay(key,value)
        for _ in 0..<100 where core.savingRelay { try? await Task.sleep(for:.milliseconds(50)) }
        let now = core.settings.object("mesh")[key] as? NSObject
        guard !core.savingRelay, now == value as? NSObject else { throw ToolFailure("The setting couldn’t be saved.") }
    }

    /// For the person's eyes.
    func shown(_ name: String, _ value: String) -> String {
        switch name {
        case "translation_language": Locale.current.localizedString(forIdentifier:value) ?? value
        case "sunset_city" where value == "auto": "phone time zone"
        default: value
        }
    }
}
