import SwiftUI

struct RelaySettings: View {
    @EnvironmentObject private var core: Friends

    private var settings: JSON { core.settings.object("mesh") }

    private func value<T>(_ key: String, default fallback: T) -> Binding<T> {
        Binding(get: { settings[key] as? T ?? fallback }, set: { core.setRelay(key, $0) })
    }

    var body: some View {
        Form {
            Section {
                Toggle(words:"SZ Chat", isOn: value("friends", default: false)).findable("SZ Chat")
                Toggle(words:"BitChat", isOn: value("bitchat", default: false)).findable("BitChat")
            } footer: {
                Words("Help nearby devices pass on encrypted messages. BitChat forwarding runs while SZ Chat is open and skips public chat.")
            }
            Section(words:"Limits") {
                Picker("Maximum hops", selection: value("hops", default: 4)) {
                    ForEach(1...7, id: \.self) { Text(String($0)) }
                }.findable("Maximum hops")
                limit("SZ Chat pictures", key: "picture_kib", initial: 64, choices: [0, 16, 32, 64, 128, 256])
                limit("Data per hour", key: "budget_kib_hour", initial: 1024,
                      choices: [16, 32, 64, 128, 256, 512, 1024, 2048, 4096, 8192, 16384])
            }
        }
        .disabled(core.savingRelay || !core.ready || !core.supportsMesh)
        .leadsToRow()
        .screen("Bluetooth relays")
        .scanButton()
        .navigationBarTitleDisplayMode(.inline)
    }

    private func limit(_ title: String, key: String, initial: Int, choices: [Int]) -> some View {
        let selected = value(key, default: initial)
        // Keep non-preset limits from another client selectable.
        let amounts = Set(choices + [selected.wrappedValue]).sorted()
        return Picker(title, selection: selected) {
            ForEach(amounts, id: \.self) { kib in
                if kib == 0 { Words("Off") }
                else if kib % 1024 == 0 { Text("\(kib / 1024) MiB") }
                else { Text("\(kib) KiB") }
            }
        }.findable(title)
    }
}
