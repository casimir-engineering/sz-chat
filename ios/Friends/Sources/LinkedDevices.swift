import SwiftUI

struct LinkedDevices: View {
    @EnvironmentObject private var core: Friends
    @State private var rename = false
    @State private var name = ""
    @State private var renameID = ""
    @State private var removal: JSON = [:]
    @State private var account = ""
    @State private var busy = false
    @State private var query = ""

    var body: some View {
        let identity = core.profile.object("id").text("friends_id")
        let devices = core.profile.object("devices")
        let rows = devices.rows("rows")
        let shown = rows.filter { PickMatch.matches(query,$0.text("name"),$0.text("detail")) }
        let requests = core.list.rows("join_requests")
        Form {
            if !requests.isEmpty {
                Section(words:"Link requests") {
                    ForEach(requests.map { DeviceEntry(id: $0.text("join_id"), row: $0) }) { item in
                        DeviceApproval(item: item, account: identity).findable("Link requests",first:item.id == requests.first?.text("join_id"))
                    }
                }
            }
            Section(words:"Your devices") {
                if rows.isEmpty {
                    Text(core.ready ? "No linked devices." : "Loading devices…").foregroundStyle(.secondary)
                }
                PickSearch(query:$query,count:rows.count)
                if shown.isEmpty && !query.isEmpty { NothingFound() }
                ForEach(shown.map { DeviceEntry(id: $0.text("device_id"), row: $0) }) { item in
                    let row = item.row
                    HStack {
                        Image(systemName: row.flag("this_computer") ? "iphone" : "laptopcomputer").shown()
                            .foregroundStyle(.tint).frame(width: 30)
                        VStack(alignment: .leading, spacing: 3) {
                            Text(row.text("name")).font(.headline)
                            Text(row.text("detail")).font(.footnote).foregroundStyle(.secondary)
                        }
                        Spacer()
                        RouteBadge(row.object("route"))
                        if row.flag("this_computer"), !row.object("rename").isEmpty {
                            Button(words:"Rename") {
                                account = identity
                                name = row.text("name")
                                renameID = item.id
                                rename = true
                            }.buttonStyle(.borderless)
                        } else if row.object("remove").text("action") == "revoke_device" {
                            Button(words:"Remove", role: .destructive) {
                                account = identity
                                removal = row.object("remove")
                            }.buttonStyle(.borderless)
                        }
                    }.findable("Your devices",first:item.id == shown.first?.text("device_id"))
                }
            }
            let elsewhere = devices.object("files"), kept = devices.object("only_here").text("label")
            if !elsewhere.isEmpty || !kept.isEmpty {
                Section {
                    if !elsewhere.isEmpty {
                        let action = elsewhere.object("action")
                        HStack {
                            Text(verbatim:elsewhere.text("label"))
                            Spacer()
                            if elsewhere.flag("copying") { ProgressView() }
                            Button(action.text("label")) {
                                account = identity
                                submit("copy_from_devices",action.flag("stop") ? ["stop":true] : [:])
                            }.buttonStyle(.borderless)
                        }.findable(elsewhere.text("label"))
                    }
                    if !kept.isEmpty { Text(verbatim:kept).foregroundStyle(.secondary) }
                }
            }
            Section {
                NavigationLink { Join() } label: { Label("Link a device", systemImage: "plus.circle").shown() }.findable("Link a device")
                if !core.ownID.isEmpty {
                    NavigationLink { MyFriendsQR() } label: { Label("My QR code", systemImage: "qrcode").shown() }.findable("My QR code")
                }
            } footer: {
                Words("On your other device, open SZ Chat and go to Settings → Devices. Choose Link a device on iPhone or iPad, or Use my existing profile on Android. Then enter this profile’s Friends ID.")
            }
        }
        .disabled(busy)
        .leadsToRow()
        .screen("Devices")
        .scanButton()
        .onChange(of: identity) { rename = false; removal = [:] }
        .alert("Rename this device", isPresented: $rename) {
            TextField("Device name", text: $name)
            Button("Save") {
                let value = name.trimmingCharacters(in: .whitespacesAndNewlines)
                guard let row = core.profile.object("devices").rows("rows").first(where: {
                    $0.text("device_id") == renameID && $0.flag("this_computer") && !$0.object("rename").isEmpty
                }), !value.isEmpty, value != row.text("name"),
                      value.utf8.count <= (row.object("rename")["max_bytes"] as? Int ?? 64) else { return }
                submit("rename_device", ["name": value])
            }.disabled(name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            Button("Cancel", role: .cancel) {}
        }
        .alert(removal.object("confirm").text("title"), isPresented: Binding(
            get: { !removal.isEmpty }, set: { if !$0 { removal = [:] } }
        ), presenting: removal) { removal in
            Button("Remove", role: .destructive) {
                let id = removal.text("device_id")
                guard !id.isEmpty, core.profile.object("devices").rows("rows").contains(where: {
                    $0.text("device_id") == id && !$0.flag("this_computer") &&
                    $0.object("remove").text("action") == "revoke_device"
                }) else { return }
                submit("revoke_device", ["device_id": id])
            }
            let copy = removal.object("confirm").object("files").object("action")
            if copy.text("action") == "copy_from_devices" {
                Button(copy.text("label")) { submit("copy_from_devices",["device_id":copy.text("device_id")]) }
            }
            Button("Cancel", role: .cancel) {}
        } message: { removal in Text(removal.object("confirm").text("body")) }
    }

    private func submit(_ intent: String, _ fields: JSON) {
        guard core.ready, !busy, !account.isEmpty, account == core.profile.object("id").text("friends_id") else { return }
        busy = true
        core.call(intent, fields, failure: { error in
            busy = false
            core.notice = error.text("message").nonempty ?? "Couldn’t update devices."
        }, done: { _ in busy = false })
    }
}

private struct DeviceEntry: Identifiable {
    let id: String
    let row: JSON
}

private struct DeviceApproval: View {
    @EnvironmentObject private var core: Friends
    let item: DeviceEntry
    let account: String
    @State private var armed: Date?
    @State private var busy = false

    var body: some View {
        let row = item.row
        let actions = row.rows("actions").filter {
            ["approve_join", "deny_join"].contains($0.text("action")) && $0.text("join_id") == item.id
        }
        VStack(alignment: .leading, spacing: 7) {
            Text(row.text("title")).font(.headline)
            Text(row.text("subtitle")).font(.subheadline).foregroundStyle(.secondary)
            if !row.text("code").isEmpty {
                Text(row.text("code")).font(.title2.monospacedDigit())
                    .accessibilityLabel(row.text("code_accessibility_label").nonempty ?? row.text("code"))
                Text(row.text("code_note")).font(.footnote).foregroundStyle(.secondary)
            }
            HStack {
                ForEach(actions.indices, id: \.self) { index in
                    let action = actions[index]
                    let approve = action.text("action") == "approve_join"
                    let arm = action.object("arm")
                    let label = approve && armed != nil ? (arm.text("label").nonempty ?? action.text("label")) : action.text("label")
                    if approve {
                        Button(label) { respond(action) }.buttonStyle(.borderedProminent)
                    } else {
                        Button(label) { respond(action) }.buttonStyle(.bordered)
                    }
                }
            }.disabled(busy || !core.ready)
        }
        .task(id: armed) {
            guard let expiry = armed else { return }
            try? await Task.sleep(for: .seconds(max(0, expiry.timeIntervalSinceNow)))
            if !Task.isCancelled && armed == expiry { armed = nil }
        }
    }

    private func respond(_ action: JSON) {
        let intent = action.text("action")
        guard !busy, core.ready, !account.isEmpty, account == core.profile.object("id").text("friends_id"),
              core.list.rows("join_requests").contains(where: {
                  $0.text("join_id") == item.id && $0.rows("actions").contains(where: {
                      $0.text("action") == intent && $0.text("join_id") == item.id
                  })
              }) else { return }
        let arm = action.object("arm")
        if !arm.isEmpty, (armed ?? .distantPast) <= .now {
            armed = Date.now.addingTimeInterval(min(10, max(1, arm["seconds"] as? Double ?? 4)))
            return
        }
        armed = nil
        busy = true
        core.call(intent, ["join_id": item.id], failure: { error in
            busy = false
            core.notice = error.text("message").nonempty ?? "That request is no longer available."
        }, done: { _ in busy = false })
    }
}

extension String {
    var nonempty: String? { isEmpty ? nil : self }
    /// Counted as the library counts.
    func cut(_ length: Int) -> String { String(String.UnicodeScalarView(unicodeScalars.prefix(length))) }
}
