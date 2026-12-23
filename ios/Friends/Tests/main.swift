import Foundation
import CoreGraphics

// Test delivery bounds without creating a Bluetooth manager.
do {
    let source = UUID()
    let peer = RelayAdmission.Link(peer: UUID())
    let reconnected = RelayAdmission.Link(peer: peer.peer)
    precondition(peer != reconnected)
    let candidates = [(RelayAdmission.Link(peer: source), 512), (peer, 128), (reconnected, 512)]
    precondition(RelayAdmission.targets(excluding: source, size: 128, candidates: candidates) == [peer])
    precondition(RelayAdmission.targets(excluding: source, size: 129, candidates: candidates) == [reconnected])
    for size in [0, 21, 513] {
        precondition(RelayAdmission.targets(excluding: source, size: size, candidates: candidates).isEmpty)
    }
    var admission = RelayAdmission()
    let batch = (0..<8).map { _ in admission.begin(now: 0)! }
    precondition(admission.begin(now: 0) == nil)
    for token in batch {
        precondition(admission.finish(token, now: 0))
        precondition(!admission.finish(token, now: 0))
        precondition(admission.begin(now: 0) != nil)
    }
    let stale = admission.begin(now: 2)!
    precondition(!admission.finish(stale, now: 4))
    for _ in 0..<16 { precondition(admission.finish(admission.begin(now: 4)!, now: 4)) }
    precondition(admission.begin(now: 4) == nil)
    precondition(admission.begin(now: 4.1) != nil)
    print("Bluetooth relay admission, expiration, MTU, duplicate and source suppression tests passed")
}

let live = Route(["kind": "online", "vpn": ["ours": true], "label": "Connected", "moving_label": "Receiving",
                  "live_routes": [["method":"lan", "state":"idle"], ["method":"relay", "state":"carrying"]]])
precondition(live.label == "Connected, Receiving")
precondition(live.indicators == [.init(method:"lan", busy:false, vpn:false), .init(method:"relay", busy:true, vpn:true)])
let carried = Route(["kind":"local", "carried":["p2p_wifi","bluetooth"], "moving":["bluetooth"]])
precondition(carried.indicators == [.init(method:"p2p_wifi", busy:false, vpn:false), .init(method:"bluetooth", busy:true, vpn:false)])
precondition(Route(["kind":"online"]).indicators.first?.method == "internet")
precondition(Route(["kind":"offline", "moving":["lan"]]).indicators.first?.method == "offline")
precondition(Route(["kind":"none"]).indicators.isEmpty)
print("Route tests passed")

import CryptoKit

let wordList = URL(fileURLWithPath: "../../stack/apps/pdf/portable/friends/service/identity/wordlist/friends-id-words-v1.txt")
let ids = FriendsID(wordList: wordList)
precondition(ids.code("@ABACUS-ABLE") == "abacus-able")
precondition(ids.scanned(codes: ["abacus-able"], text: []) == "abacus-able")
precondition(ids.scanned(codes: [], text: ["Friends ID", "abacus-", "able"]) == "abacus-able")
precondition(ids.scanned(codes: [], text: ["Friends ID", "abacus–bright"]) == "abacus-bright")
precondition(ids.scanned(codes: [], text: ["@abacus-able"]) == "abacus-able")
precondition(ids.scanned(codes: [], text: ["abacus-able", "abacus-bright"]) == nil)
precondition(ids.scanned(codes: ["https://example.invalid/@abacus-able"], text: ["abacus-able"]) == nil)
precondition(ids.scanned(codes: [], text: ["Send request"]) == nil)
precondition(ids.scanned(codes: [], text: ["abacus-able\u{202E}"]) == nil)
precondition(FriendsID(wordList: nil).code("abacus-able") == nil)
print("Friends ID recognition tests passed")

let wakeTarget = "64adebad-9529-4cf4-8f22-df12918475dd"
let wakeEvent = "d41a5ca4-fc23-47da-a1ca-8ca17828e1df"
let wakeTime = 1_700_000_000
let wakeKey = Data(0..<32)
var wake: JSON = ["v": 1, "kind": "call", "target": wakeTarget, "event": wakeEvent, "issued": wakeTime,
                  "expires": wakeTime + 25, "call": "0123456789abcdef0123456789abcdef",
                  "mac": "UoiSy9STBffntByRY9Pnpuq/SvEhelvkWGUCbBSzBlo="]
func checkWake(_ value: JSON, kind: PushEnvelope.Kind = .call, target: String = wakeTarget,
               now: Int = wakeTime) -> PushEnvelope? {
    let aps: JSON = kind == .call ? [:] : ["content-available":1]
    return PushEnvelope.validate(["aps": aps, "sz_wake": value], expected: kind, target: target, key: wakeKey, now: now)
}
let callWake = checkWake(wake)!
precondition(callWake.callID == "0123456789abcdef0123456789abcdef")
precondition(checkWake(wake, target: wakeEvent) == nil)
precondition(checkWake(wake, now: wakeTime + 25) == nil)
precondition(checkWake(wake, now: wakeTime - 6) == nil)
var changedWake = wake
changedWake["call"] = String(repeating: "f", count: 32)
precondition(checkWake(changedWake) == nil)
changedWake = wake
changedWake["v"] = true
precondition(checkWake(changedWake) == nil)
changedWake = wake
changedWake["caller"] = "Private name"
precondition(checkWake(changedWake) == nil)
var replay = PushReplay()
precondition(replay.record(callWake, now: wakeTime))
precondition(!replay.record(callWake, now: wakeTime + 1))
var restoredReplay = try JSONDecoder().decode(PushReplay.self, from: JSONEncoder().encode(replay))
precondition(!restoredReplay.record(callWake, now: wakeTime + 2))
wake["kind"] = "message"
wake["expires"] = wakeTime + 290
wake["call"] = nil
wake["mac"] = "AX+w5B5q9ChIdh5702z3TJ9JUa6fQExXZ0hWkWjmlAY="
precondition(checkWake(wake, kind: .message)?.kind == .message)
for invalid in [JSON(), ["content-available":true], ["content-available":1,"alert":"text"], ["sound":"default"]] {
    precondition(PushEnvelope.validate(["aps":invalid,"sz_wake":wake],expected:.message,
                                        target:wakeTarget,key:wakeKey,now:wakeTime) == nil)
}
precondition(checkWake(wake, kind: .call) == nil)
print("Push wake HMAC, account scope, expiry and persisted replay checks passed")

var draft = Draft(body: "Yes!", quote: Draft.excerpt("one\r\n\r\ntwo"))
precondition(draft.outgoing == "> one\n> \n> two\n\nYes!")
precondition(Draft.parse(draft.outgoing) == (draft.quote, draft.body))
precondition(Draft.parse("> one\nnot quoted\n\nYes!").quote.isEmpty)
precondition(Draft.excerpt(String(repeating: "🥭", count: 241)).count == 240)
var state = ChatState()
state.togglePin("b")
precondition(state.ordered(["a","b","c"], archive: false) == ["b","a","c"])
state.toggleArchive("b")
precondition(state.ordered(["a","b","c"], archive: false) == ["a","c"])
precondition(state.ordered(["a","b","c"], archive: true) == ["b"])
state.togglePin("b")
precondition(!state.archived.contains("b"))
let friend: [String:Any] = ["conversation_id":"b", "drop_label":"Send", "blocked":false]
precondition(ChatState.canForward(friend, from:"a"))
precondition(!ChatState.canForward(friend, from:"b"))
for key in ["drop_label","blocked","conversation_id"] {
    var row = friend
    row.removeValue(forKey: key)
    precondition(!ChatState.canForward(row, from:"a"))
}
state.update(draft, in:"a")
state.acknowledge(Draft(body:"Older"), in:"a")
precondition(state.drafts["a"] == draft)
let vaultRoot = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
try FileManager.default.createDirectory(at: vaultRoot, withIntermediateDirectories: false)
defer { try? FileManager.default.removeItem(at: vaultRoot) }
let key = SymmetricKey(size: .bits256)
let vault = LocalVault(device: "first", root: vaultRoot, key: key)
try vault.write(state)
let restored = try vault.read()
precondition(restored == state)
var bytes = try Data(contentsOf: vault.url)
precondition(bytes.range(of: Data("Yes!".utf8)) == nil)
let other = LocalVault(device: "second", root: vaultRoot, key: key)
try bytes.write(to: other.url)
precondition((try? other.read()) == nil)
bytes[bytes.count-1] ^= 1
try bytes.write(to: vault.url)
precondition((try? vault.read()) == nil)
state.acknowledge(draft, in:"a")
precondition(state.drafts.isEmpty)
print("Draft, quote, forwarding, pin, archive and private state checks passed")

precondition(Appearance.allCases.map(\.rawValue) == ["Day","Night","System","Sunset"])
let city = City.resolve(TimeZone(identifier:"Asia/Shanghai")!)
precondition(city.name == "Shenzhen")
let noon = ISO8601DateFormatter().date(from:"2026-12-21T04:00:00Z")!
let day = Solar.at(noon, city:city)
let night = Solar.at(noon.addingTimeInterval(43200), city:city)
precondition(!day.night && day.top == 0xffffff)
precondition(night.night && night.horizon == 0)
let twilight = Solar.at(noon.addingTimeInterval(6*3600), city:city)
precondition(twilight.top != night.top && twilight.top != day.top)
print("Appearance and local sunset checks passed")

let groupID = String(repeating:"1a", count:16)
let localID = "group:" + groupID
precondition(GroupChat.rawID(localID) == groupID)
for value in [groupID, "group:bad", "group:" + groupID.uppercased(), "c_mei"] {
    precondition(GroupChat.rawID(value) == nil)
}
let peers: [JSON] = ["a","b","c"].map { ["conversation_id":$0, "blocked":false,"drop_label":"Send"] }
let creation = GroupChat.creation("  Weekend  ", ids:["a","b"], contacts:peers, token:"test")
precondition(creation?.text("title") == "Weekend")
precondition(creation?["conversation_ids"] as? [String] == ["a","b"])
for group in [["a"],["a","x"],["a","you"]] {
    precondition(GroupChat.creation("Weekend",ids:Set(group),contacts:peers,token:"test") == nil)
}
for title in ["  ",String(repeating:"a",count:81)] {
    precondition(GroupChat.creation(title,ids:["a","b"],contacts:peers,token:"test") == nil)
}
var group: JSON = ["group_id":groupID, "title":"Weekend", "member_count":3, "can_send":true, "messages":[
    ["message_id":"a","sender":"Sam","outgoing":false,"text":"Hi"],
    ["message_id":"b","sender":"You","outgoing":true,"text":"Bye","state":"queued"]]]
for status in ["invited","waiting","declined","unavailable","new","active"] {
    group["state"] = status
    let view = GroupChat.snapshot(group)!
    precondition(view.text("conversation_id") == localID)
    precondition(view.object("composer").flag("enabled") == (status == "active"))
    precondition(view.rows("items")[0].text("group_sender") == "Sam")
    precondition(view.rows("items")[1].text("direction") == "out")
    precondition(view.rows("items")[1].object("status").text("label") == "Queued")
}
group["can_send"] = false
precondition(!GroupChat.snapshot(group)!.object("composer").flag("enabled"))
group["messages"] = [
    ["message_id":"abc","sender":"Sam","sender_conversation_id":"c1","text":"One"],
    ["message_id":"abc","sender":"Sam","sender_conversation_id":"c2","text":"Two"]]
let groupItems = GroupChat.snapshot(group)!.rows("items")
precondition(groupItems[0].text("item_id") != groupItems[1].text("item_id"))
group["state"] = "unavailable"
group["unavailable_reason"] = "group_single_device"
let unavailable = GroupChat.snapshot(group)!
precondition(!unavailable.object("composer").flag("enabled"))
precondition(unavailable.text("group_notice") == GroupChat.originalDeviceOnly)
precondition(GroupChat.row(group)!.text("subtitle") == GroupChat.originalDeviceOnly)
precondition(GroupChat.reason("not_found") == nil)
print("Group membership, identity and composer tests passed")

let frames = VoiceFrames()
let firstHalf = Data(repeating:0x55,count:960)
let secondHalf = Data(repeating:0xaa,count:960)
frames.append(firstHalf)
precondition(frames.take() == nil)
frames.append(secondHalf)
precondition(VoiceFrames.decode(frames.take()!) == firstHalf + secondHalf)
precondition(VoiceFrames.decode(firstHalf.base64EncodedString()) == nil)
precondition(VoiceFrames.decode(String(repeating:"*",count:2560)) == nil)
for i in 0..<10 { frames.append(Data(repeating:UInt8(i),count:1920)) }
precondition(VoiceFrames.decode(frames.take()!)?.first == 4)
frames.mute(true)
frames.append(firstHalf + secondHalf)
frames.mute(false)
precondition(frames.take() == nil)
for method in ["internet","lan","p2p_wifi","bluetooth","relay","other",""] {
    let call = CallState(["call_id":"abc","conversation_id":"c","state":"active","route":method])
    precondition(call.allowed == ["internet","lan","p2p_wifi","bluetooth"].contains(method))
    precondition(call.interval == 0.02)
}
precondition(CallState(["state":"active"]).state == .idle)
var room: JSON = ["state":"active","call_id":"room","conversation_id":groupID,"group_id":groupID,
                  "conference":true,"host":true,"route":"mixed","transport":"mixed","participants":5,
                  "name":"Devices","host_name":"You"]
let hostCall = CallState(room)
precondition(hostCall.allowed && hostCall.conference && hostCall.canPublish && !hostCall.canReceive)
precondition(hostCall.participants == 5 && hostCall.interval == 0.02)
room["host"] = false
precondition(!CallState(room).allowed)
room["route"] = "bluetooth"
room["transport"] = "bluetooth"
room["host_name"] = "Mira"
let guestCall = CallState(room)
precondition(guestCall.allowed && !guestCall.canPublish && guestCall.canReceive)
precondition(guestCall.transport == "Bluetooth" && guestCall.name == "Devices" && guestCall.hostName == "Mira")
room["conference_media"] = true
let participant = CallState(room)
precondition(participant.canPublish && participant.canReceive && !participant.host)
room["host"] = true
room["route"] = "mixed"
room["transport"] = "mixed"
let fullHost = CallState(room)
precondition(fullHost.canPublish && fullHost.canReceive && fullHost.allowed)
precondition(!fullHost.needsContinuityHint)
room["continuity_ready"] = false
precondition(CallState(room).needsContinuityHint)
room["continuity_ready"] = true
precondition(!CallState(room).needsContinuityHint)
room["continuity_ready"] = false
room["participants"] = 2
precondition(!CallState(room).needsContinuityHint)
room["participants"] = 3
room["host"] = false
precondition(!CallState(room).allowed)
room["continuing"] = true
room["reconnecting"] = true
let migrating = CallState(room)
precondition(migrating.allowed && migrating.reconnecting && !migrating.host && migrating.id == participant.id)
precondition(!migrating.needsContinuityHint)
room["reconnecting"] = false
let continued = CallState(room)
precondition(continued.allowed && continued.group == guestCall.group && continued.canPublish)
precondition(migrating.canFollow(participant) && continued.canFollow(migrating))
precondition(!continued.canFollow(CallState()) && !participant.canFollow(continued))
precondition(!participant.canFollow(guestCall) && !participant.canFollow(fullHost))
precondition(!CallState(["state":"active","call_id":"x","conversation_id":"c","route":"lan","transport":"relay"]).allowed)
room["route"] = "relay"
precondition(!CallState(room).allowed)
room["conversation_id"] = "not-this-group"
precondition(!CallState(room).allowed)
room["conference"] = false
precondition(!CallState(room).allowed)
let malformed: JSON = ["state":"active","call_id":"room","conversation_id":"c","route":"mixed","transport":"mixed"]
precondition(!CallState(malformed).allowed)
print("Conference role, migration, group binding, participant count and Bluetooth checks passed")
var selection = VideoSelection()
let alice: JSON = ["id":"a","name":"Alice","kind":"camera"]
let bo: JSON = ["id":"b","name":"Bo","kind":"camera"]
var feeds: JSON = ["conference":true,"conference_media":true,"video_sources":[alice,bo],
                   "video_source":"a","video_source_name":"Alice","video_kind":"camera"]
precondition(selection.update(feeds,ready:true) && selection.current?.name == "Alice")
precondition(!selection.update(feeds,ready:true) && selection.choices.count == 2)
precondition(!selection.select("unknown") && selection.select("b") && selection.current == nil)
var focusFields = JSON()
selection.attach(to:&focusFields)
precondition(focusFields.text("video_focus") == "b")
_ = selection.update(feeds,ready:true)
precondition(selection.current == nil)
feeds["video_source"] = "b"
feeds["video_source_name"] = "Bo"
precondition(selection.update(feeds,ready:true) && selection.current?.label == "Bo · Camera")
feeds["video_sources"] = [alice]
feeds["video_source"] = "a"
feeds["video_source_name"] = "Alice"
precondition(selection.update(feeds,ready:true) && selection.focus.isEmpty && selection.current?.id == "a")
feeds["continuing"] = true
precondition(selection.update(feeds,ready:true))
feeds["video_kind"] = "screen"
precondition(selection.update(feeds,ready:true) && selection.current == nil)
feeds["video_sources"] = [["id":"a","name":"Alice","kind":"screen"]]
precondition(selection.update(feeds,ready:true) && selection.current?.kind == .screen)
feeds["video_source"] = ""
precondition(selection.update(feeds,ready:true) && selection.current == nil)
feeds["video_source"] = "a"
feeds["reconnecting"] = true
_ = selection.update(feeds,ready:true)
precondition(selection.choices.isEmpty && selection.current == nil)
precondition(selection.update(["video_kind":"camera"],ready:true) && !selection.multiple)
var directFields = JSON()
selection.attach(to:&directFields)
precondition(directFields.isEmpty)
print("Publisher identity, explicit focus, stale frames, departure, reconnect and legacy media checks passed")
func verifyGallery() {
    var selection = VideoSelection()
    var gallery = VideoGallery()
    let screen: JSON = ["id":"c","name":"Chen","kind":"screen"]
    let second: JSON = ["id":"d","name":"Devi","kind":"screen"]
    let extra: JSON = ["id":"e","name":"Edward","kind":"camera"]
    let boFrame: JSON = ["video_source":"b","video_source_name":"Bo","video_kind":"camera"]
    var data: JSON = ["conference":true,"conference_media":true,"video_gallery":true,
                      "video_source":"a","video_source_name":"Alice","video_kind":"camera",
                      "video_sources":[alice,bo],"video_tiles":[boFrame,boFrame]]
    func refresh() -> Bool {
        _ = selection.update(data,ready:true)
        return gallery.update(data,selection:selection,ready:true)
    }
    func poll(_ view: Bool) -> JSON {
        var fields = JSON()
        gallery.attach(to:&fields,viewing:view)
        return fields
    }
    precondition(refresh() && gallery.supported)
    precondition(!poll(false).flag("video_gallery") && poll(true).flag("video_gallery"))
    precondition(gallery.frames(data).map { $0.0.id } == ["a","b"])
    data["video_sources"] = [alice,bo,screen]
    precondition(!refresh() && gallery.presenter?.id == "c" && gallery.visible.count == 1)
    precondition(gallery.frames(data).isEmpty) // old primary while waiting for presentation
    gallery.choose(.grid)
    precondition(gallery.presenter == nil && gallery.visible.count == 3 && poll(true).flag("video_grid"))
    gallery.choose(.pin("b"))
    precondition(gallery.presenter?.id == "b" && poll(true).text("video_focus") == "b")
    precondition(poll(false).text("video_focus").isEmpty)
    data["video_sources"] = [alice,bo,screen,second,extra]
    precondition(!refresh() && gallery.visible.map(\.id) == ["b"])
    gallery.choose(.automatic)
    precondition(gallery.presenter == nil && gallery.visible.map(\.id) == ["a","b","c","d"])
    data["video_tiles"] = [
        ["video_source":"b","video_source_name":"Bo","video_kind":"screen"],
        ["video_source":"b","video_source_name":"Alice","video_kind":"camera"],
        ["video_source":"e","video_source_name":"Edward","video_kind":"camera"]]
    precondition(gallery.frames(data).count == 1)
    gallery.choose(.pin("b"))
    data["video_sources"] = [alice,screen]
    precondition(!refresh() && gallery.layout == .automatic && gallery.presenter?.id == "c")
    data["continuing"] = true
    precondition(refresh())
    data["video_gallery"] = false
    precondition(refresh() && poll(true).isEmpty && !gallery.supported)
}
verifyGallery()
func verifyScreenViewing() {
    var selection = VideoSelection()
    var gallery = VideoGallery()
    func update(_ data: JSON) {
        _ = selection.update(data,ready:true)
        _ = gallery.update(data,selection:selection,ready:true)
    }
    func next(_ current: VideoViewing = .waiting, permitted: Bool = true) -> VideoViewing {
        current.following(selection,gallery:gallery,permitted:permitted)
    }
    update(["video_kind":"camera"])
    precondition(next() == .automatic && next(permitted:false) == .waiting)
    update(["conference":true,"video_kind":"camera"])
    precondition(next() == .automatic && next(.hidden) == .hidden)
    update(["video_kind":"screen"])
    precondition(next() == .automatic && next(.hidden) == .hidden)
    precondition(next(permitted:false) == .waiting && next(.automatic,permitted:false) == .waiting)
    update(["video_kind":"camera"])
    precondition(next(.automatic) == .automatic && next(.hidden) == .hidden)
    update(["video_kind":"off"])
    precondition(next(.automatic) == .waiting && next(.hidden) == .hidden)
    let screen: JSON = ["id":"c","name":"Chen","kind":"screen"]
    let other: JSON = ["id":"d","name":"Devi","kind":"screen"]
    var room: JSON = ["conference":true,"conference_media":true,"video_gallery":true,
                      "video_sources":[alice,bo,screen],"video_source":"a",
                      "video_source_name":"Alice","video_kind":"camera"]
    update(room)
    precondition(next() == .automatic && gallery.visible.map(\.id) == ["c"])
    precondition(gallery.frames(room).isEmpty)
    gallery.choose(.pin("a"))
    precondition(next(.requested) == .requested && next() == .waiting && gallery.presenter?.id == "a")
    gallery.choose(.grid)
    precondition(next(.requested) == .requested && next() == .waiting && gallery.visible.count == 3)
    gallery.choose(.automatic)
    room["video_sources"] = [alice,bo,screen,other]
    update(room)
    precondition(next(.automatic) == .automatic && gallery.presenter == nil && next(.requested) == .requested)
    precondition(gallery.visible.count == 4 && next(.hidden) == .hidden)
    room["video_sources"] = [alice,bo]
    update(room)
    precondition(next(.automatic) == .automatic && gallery.visible.count == 2 && next(.hidden) == .hidden)
    room["video_sources"] = [alice,bo,screen]
    room["video_gallery"] = false
    room["video_source"] = "c"
    room["video_kind"] = "screen"
    update(room)
    precondition(next() == .automatic && next(.hidden) == .hidden)
    room["reconnecting"] = true
    update(room)
    precondition(next(.automatic) == .waiting && next(.hidden) == .hidden)
}
verifyScreenViewing()
print("Automatic screen, hidden, camera, competing shares, pin and grid policy passed")
print("Gallery consent, four-tile limit, frame identity, automatic presenter, pin and grid override passed")
print("Direct route restrictions, microphone mute and 48 kHz 20 ms PCM tests passed")

func verifyCallPolicy() {
    let samples = CallInputMonitor()
    samples.sample(at:1)
    precondition(!samples.stalled(at:3.4) && samples.stalled(at:3.6))
    samples.sample(at:4)
    precondition(!samples.stalled(at:6) && samples.stalled(at:7))
    var invite: JSON = ["state":"incoming","call_id":"invite1","conversation_id":"friend","route":"lan"]
    var binding = CallBinding()
    let first = binding.register(CallState(invite))!
    precondition(binding.register(CallState(invite)) == nil)
    invite["state"] = "active"
    precondition(binding.matches(first,CallState(invite)))
    precondition(!binding.matches(UUID(),CallState(invite)))
    invite["call_id"] = "invite2"
    precondition(!binding.matches(first,CallState(invite)))
    invite["state"] = "incoming"
    var second = CallBinding()
    precondition(second.register(CallState(invite)) != first)
    precondition(!second.matches(first,CallState(invite)))
    invite["route"] = "relay"
    var invalid = CallBinding()
    precondition(invalid.register(CallState(invite)) == nil)
    var group: JSON = ["state":"incoming","call_id":"g1","conversation_id":String(repeating:"a",count:32),
                       "group_id":String(repeating:"a",count:32),"conference":true,"conference_media":true,
                       "route":"bluetooth","transport":"bluetooth"]
    var conference = CallBinding()
    let groupID = conference.register(CallState(group))!
    group["state"] = "active"
    group["continuing"] = true
    group["route"] = "mixed"
    group["transport"] = "mixed"
    precondition(conference.matches(groupID,CallState(group)))
    group["host"] = true
    precondition(!conference.matches(groupID,CallState(group)))
    for i in 0..<128 {
        let active = i & 1 != 0, allowed = i & 2 != 0, granted = i & 4 != 0
        let managed = i & 8 != 0, activated = i & 16 != 0, covered = i & 32 != 0, interrupted = i & 64 != 0
        let capture = CallPolicy.capture(active:active,allowed:allowed,granted:granted,managed:managed,
                                         activated:activated,covered:covered,interrupted:interrupted)
        if !active || !allowed || !granted || interrupted { precondition(!capture) }
        else if managed { precondition(capture == activated) }
        else { precondition(capture != covered) }
    }
    precondition(CallPolicy.poll(ready:true,supported:true,background:true,ring:true,hasCall:false))
    precondition(!CallPolicy.poll(ready:true,supported:true,background:true,ring:false,hasCall:false))
    precondition(CallPolicy.poll(ready:true,supported:true,background:true,ring:false,hasCall:true))
    precondition(!CallPolicy.poll(ready:false,supported:true,background:true,ring:true,hasCall:true))
}
verifyCallPolicy()
print("CallKit action identity, group handoff, lock, mute and audio activation guards passed")

let media = vaultRoot.appendingPathComponent("incoming", isDirectory:true)
try FileManager.default.createDirectory(at:media, withIntermediateDirectories:false)
let video = media.appendingPathComponent("video.mp4")
try Data("#EXTM3U\n".utf8).write(to:video)
precondition(PrivateMedia.inspect(video, below:media) == nil)
try Data([0,0,0,24] + Array("ftypmp42".utf8)).write(to:video)
precondition(PrivateMedia.inspect(video, below:media) == .video)
let link = media.appendingPathComponent("link.mp4")
try FileManager.default.createSymbolicLink(at:link, withDestinationURL:video)
precondition(PrivateMedia.inspect(link, below:media) == nil)
let external = vaultRoot.appendingPathComponent("outside.m4a")
try firstHalf.write(to:external)
precondition(PrivateMedia.inspect(external, below:media) == nil)
let audio = media.appendingPathComponent("recording.m4a")
try firstHalf.write(to:audio)
precondition(PrivateMedia.inspect(audio, below:media) == .voice)
print("Media format, symlink, playlist and directory boundary tests passed")

let connecting = CallState(["state":"outgoing","call_id":"x","conversation_id":"c","connecting":true])
precondition(connecting.connecting && !connecting.allowed && connecting.interval == 0.25)
let sps = Data([0x67,0x42,0xe0,0x1f])
let pps = Data([0x68,0xce,0x38])
let idr = Data([0,0,0,3,0x65,0x88,0x84])
let inter = Data([0,0,0,2,0x41,0x82])
let keyframe = AnnexB.annexB(idr, parameters:[sps,pps])!
let parsed = AnnexB.unpack(keyframe)!
precondition(parsed.key && parsed.sequence == sps && parsed.picture == pps && parsed.payload == idr)
precondition(AnnexB.annexB(idr, parameters:[]) == nil)
precondition(AnnexB.unpack(Data([0,0,1,0x65])) == nil)
precondition(AnnexB.unpack(Data([0,0,1,0x41,0x82]))?.payload == inter)
precondition(AnnexB.unpack(AnnexB.annexB(inter, parameters:[])!)?.key == false)
precondition(AnnexB.unpack(Data([0,0,0,1,0x81,0x82])) == nil)
precondition(AnnexB.annexB(Data([255,255,255,255,1]), parameters:[]) == nil)
precondition(AnnexB.unpack(Data([0,0,0,1,0,0,1,0x65])) == nil)
precondition(VideoPacket(keyframe, rotation:45) == nil)
precondition(VideoPacket(Data(repeating:0,count:131073), rotation:0) == nil)
for rotation in [0,90,180,270] {
    let packet = VideoPacket(keyframe, rotation:rotation)!
    var poll = JSON()
    packet.attach(to:&poll, kind:.off)
    precondition(poll.isEmpty)
    packet.attach(to:&poll, kind:.screen)
    precondition(poll.text("video_kind") == "screen" && VideoPacket(frame:poll)?.rotation == rotation)
    precondition(VideoPacket(frame:poll)?.bytes == keyframe)
}
print("Direct-call connecting, H.264 packet, framing, rotation and size checks passed")

var capabilities = VideoSupport(send:[.hevc,.avc],receive:[.av1,.hevc,.avc])
capabilities.failed(.hevc,sending:true)
capabilities.failed(.av1,sending:false)
var negotiated = JSON()
capabilities.advertise(&negotiated)
precondition(negotiated["video_encoders"] as? [String] == ["avc"])
precondition(negotiated["video_decoders"] as? [String] == ["hevc","avc"])
precondition(VideoFormat.dimensions(1080,1920) && !VideoFormat.dimensions(1081,1081))
precondition(VideoPacket(keyframe,rotation:0,codec:.hevc,width:1921,height:100,key:true) == nil)
precondition(VideoPacket(frame:["video":keyframe.base64EncodedString()])?.width == 0)
let av1 = Data(base64Encoded:"EgAKCwIAAAUd/+PEr5AEMhQQAIsAgUUIIEAAAAMk/8yGt0Nn6A==")!
precondition(AV1Sequence.atom(av1,width:256,height:144)?.first == 0x81)
precondition(AV1Sequence.atom(av1,width:512,height:144) == nil)
precondition(AV1Sequence.atom(Data([0x0a,0xff,0xff,0xff,0xff]),width:256,height:144) == nil)
var framing = AutoFraming()
let original = framing.tick(0)
framing.observe([CGRect(x:0.72,y:0.35,width:0.15,height:0.22)],now:0.1)
let eased = framing.tick(0.1)
precondition(eased.width > 0.76 && eased.width < 1 && eased.midX > 0.5 && original.contains(eased))
for i in 2...50 { _ = framing.tick(Double(i)/10) }
precondition(framing.crop.width > 0.999)
framing.observe([CGRect(x:0.1,y:0.1,width:0.1,height:0.1),CGRect(x:0.8,y:0.1,width:0.15,height:0.1)],now:5.1)
precondition(framing.tick(5.1).width > 0.999)
let screenLow = VideoTuning(screen:true,kbps:160,datagram:true)
let cameraLow = VideoTuning(screen:false,kbps:160,datagram:true)
let screenHigh = VideoTuning(screen:true,kbps:1200,datagram:true)
precondition(screenLow.fps < cameraLow.fps && screenLow.longest > cameraLow.longest)
precondition(screenLow.saturation < screenHigh.saturation && screenLow.backgroundRadius > screenHigh.backgroundRadius)
let steady = [720,1000,1600].map { VideoTuning(screen:false,kbps:$0,datagram:true) }
precondition(steady.allSatisfy { $0.fps == 24 && $0.longest == 1280 })
precondition(steady[1].backgroundRadius == 0 && steady[2].saturation == 1)
precondition(VideoTuning(screen:true,kbps:3200,datagram:false).kbps == 480)
for datagram in [false,true] {
    for (rate,cap) in [(32,2200),(48,3300)] {
        let camera = VideoTuning(screen:false,kbps:rate,datagram:datagram)
        let screen = VideoTuning(screen:true,kbps:rate,datagram:datagram)
        precondition(camera.kbps == rate && screen.kbps == rate)
        precondition(camera.encoderKbps == rate * 3 / 4 && screen.encoderKbps == camera.encoderKbps)
        precondition(camera.burstLimit?.bytes == cap && screen.burstLimit?.bytes == cap)
        precondition(camera.fps == (rate == 32 ? 2 : 3) && screen.fps == 1)
        precondition(camera.longest == (rate == 32 ? 256 : 320) && screen.longest > camera.longest)
    }
    precondition(VideoTuning(screen:false,kbps:96,datagram:datagram).burstLimit == nil)
}
for (rate,cap) in [(12,2240),(24,3360),(48,5040),(96,7840),(160,11200),(256,15680)] {
    let camera = VideoTuning(screen:false,kbps:rate,datagram:false,radio:true)
    let screen = VideoTuning(screen:true,kbps:rate,datagram:false,radio:true)
    precondition(camera.kbps == rate && screen.kbps == rate && RadioVideoTier.at(rate).bytes == cap)
    precondition(camera.fps > screen.fps && camera.backgroundRadius > 0)
    if rate == 12 {
        precondition(camera.fps == 2 && screen.fps == 1)
        let start = camera.dimensions(width:1920,height:1080,edgeLimit:1920,radio:true)
        precondition(start.canvas == CGSize(width:192,height:108) && start.canvas == start.content)
    }
    for (w,h) in [(1920,1080),(1080,1920),(640,480),(900,4800),(60,90),(3840,2160)] {
        for tuning in [camera,screen] {
            let low = tuning.dimensions(width:w,height:h,edgeLimit:128,radio:true)
            precondition(min(low.canvas.width,low.canvas.height) >= 96)
            precondition(low.canvas.width >= low.content.width && low.canvas.height >= low.content.height)
        }
    }
    if rate >= 24 { precondition(camera.longest >= 426) }
}
var easing = VideoTuning(screen:false,kbps:480,datagram:true)
easing.smooth(from:steady[2],elapsed:0.04)
precondition(easing.saturation > 0.9 && easing.backgroundRadius > 0 && easing.backgroundRadius < 0.5)
var tracked = AutoFraming()
let crowd = (0..<25).map { CGRect(x:0.03 + Double($0 % 5) * 0.19,y:0.02 + Double($0/5) * 0.2,width:0.1,height:0.1) }
_ = tracked.tick(0)
tracked.observe(crowd,now:0.1)
_ = tracked.tick(0.1)
precondition(tracked.faces.count == 6 && crowd.allSatisfy { box in tracked.faces.contains { $0.bounds.contains(box) } })
for i in 2...4 { tracked.observe(crowd,now:Double(i)/10); _ = tracked.tick(Double(i)/10) }
let locked = tracked.faces.map(\.strength).max()!
tracked.observe([],now:0.5)
_ = tracked.tick(0.8)
let fading = tracked.faces.map(\.strength).max()!
precondition(fading > 0 && fading < locked && locked < 1)
_ = tracked.tick(2)
precondition(tracked.faces.isEmpty)
tracked.observe(crowd,now:2.1)
_ = tracked.tick(2.1)
precondition(tracked.faces.allSatisfy { $0.strength > 0 && $0.strength < 0.9 })
print("Codec downgrade isolation, AV1 sequence, smooth framing, fallback and screen tuning tests passed")

let many: [JSON] = (0..<5000).map { index in
    ["conversation_id":"id\(index)", "blocked":false, "drop_label":"Send",
     "title":index == 4999 ? "Mélanie" : "Friend \(index)"]
}
let directory = InviteDirectory(many + [many[0],["conversation_id":"blocked","blocked":true,"drop_label":"Send"]])
precondition(directory.ids.count == 5000 && directory.entries.count == 5000)
precondition(directory.matching("  MELANIE ").first?.id == "id4999")
let large = GroupChat.creation("Weekend",ids:directory.ids,contacts:many,token:"new")!
precondition(large.text("distribution") == "owner")
precondition((large["conversation_ids"] as? [String])?.count == 5000)
precondition(GroupChat.creation("Direct",ids:directory.ids,contacts:many,token:"direct",direct:true) == nil)
precondition(GroupChat.creation("Direct",ids:["id1","id2"],contacts:many,token:"direct",direct:true)!["distribution"] == nil)
var ownerGroup: JSON = ["group_id":groupID,"distribution":"owner","member_count":501,"joined_count":14,
    "is_creator":true,"creator_name":"Lee","has_more_members":true,"members":Array(many.prefix(500)),
    "state":"active","can_send":true]
var firstJoin = ownerGroup
firstJoin["state"] = "waiting"
precondition(GroupChat.snapshot(firstJoin)!.object("header").text("subtitle") == "Waiting for the first member")
let ownerView = GroupChat.snapshot(ownerGroup)!
precondition(GroupChat.canHost(ownerView,id:localID))
precondition(!GroupChat.canHost(ownerView,id:"group:" + String(repeating:"0",count:32)))
precondition(!GroupChat.canHost(GroupChat.snapshot(firstJoin)!,id:localID))
var legacy = firstJoin
legacy.removeValue(forKey:"is_creator")
legacy.removeValue(forKey:"distribution")
legacy["state"] = "active"
legacy["members"] = [["self":true,"creator":true]]
precondition(GroupChat.canHost(GroupChat.snapshot(legacy)!,id:localID))
legacy["is_creator"] = false
precondition(!GroupChat.canHost(GroupChat.snapshot(legacy)!,id:localID))
precondition(ownerView.text("audience_label") == "14 of 501 joined")
var roster = GroupRoster(ownerView)
precondition(roster.request?["offset"] as? Int == 500)
let page: JSON = ["member_offset":500,"has_more_members":false,"members":[many[500]]]
precondition(!roster.append(page,for:"other"))
precondition(roster.append(page,for:localID) && roster.request == nil && roster.people.count == 501)
precondition(!roster.append(page,for:localID))
ownerGroup["is_creator"] = false
ownerGroup.removeValue(forKey:"joined_count")
ownerGroup["members"] = Array(many.prefix(2))
ownerGroup["messages"] = [["outgoing":true, "state":"accepted_by_owner", "text":"hello", "message_id":"a"],
                          ["sender":"Alex · 3d4c3568", "sender_conversation_id":"member-3d4c3568", "message_id":"b","text":"OK"]]
let guestView = GroupChat.snapshot(ownerGroup)!
precondition(!GroupChat.canHost(guestView,id:localID))
precondition(GroupRoster(guestView).request == nil)
precondition(guestView.text("audience_label") == "500 invited by Lee")
precondition(guestView.rows("items")[0].object("status").text("label") == "Accepted by creator")
precondition(guestView.rows("items")[1].text("group_sender") == "Alex · 3d4c3568")
ownerGroup["state"] = "waiting"
let awaiting = GroupChat.snapshot(ownerGroup)!
precondition(!awaiting.object("composer").flag("enabled"))
precondition(awaiting.object("header").text("subtitle") == "Awaiting creator confirmation")
print("5,000-contact owner selection, optional direct groups, guest privacy, member pages and creator receipts passed")

var nearbyBook = NearbyDirectory()
let nearbyIncoming: JSON = ["conversation_id":"c1", "title":"Alex", "request_direction":"incoming",
                           "unconfirmed_answer":true, "subtitle":"Answer to ID request",
                           "actions":[["action":"accept_request"], ["action":"decline_request"], ["action":"block"]]]
let nearbyOutgoing: JSON = ["conversation_id":"c2", "title":"Alex", "request_direction":"outgoing"]
let visible: JSON = ["title":"Alex","nearby_id":"n1","action":["action":"send_request"]]
let otherNearby: JSON = ["conversation_id":"c3", "title":"Alex"]
let nearbyBlocked: JSON = ["conversation_id":"c4", "blocked":true]
nearbyBook.update([nearbyOutgoing,nearbyIncoming,nearbyBlocked])
precondition(nearbyBook.pending.map(\.id) == ["c/c1","c/c2"])
let requestRow = nearbyBook.pending[0]
precondition(requestRow.row.flag("unconfirmed_answer") && requestRow.row.text("subtitle") == "Answer to ID request")
precondition(requestRow.allows("accept_request") && requestRow.allows("decline_request"))
precondition(!requestRow.allows("block") && !requestRow.allows("cancel_request"))
precondition(nearbyBook.pending[1].allows("cancel_request") && !nearbyBook.pending[1].allows("accept_request"))
let discoveries = nearbyBook.people([nearbyIncoming,nearbyOutgoing,visible,visible,otherNearby,["conversation_id":"c4"],[:]])
precondition(discoveries.map(\.id) == ["n/n1","c/c3"])
precondition(discoveries[0].allows("send_request") && !discoveries[1].allows("send_request"))
precondition(nearbyBook.people([]).isEmpty && nearbyBook.pending.count == 2)
nearbyBook.update([["conversation_id":"c1","drop_label":"Send"],otherNearby])
precondition(nearbyBook.accepted.map(\.id) == ["c/c1"] && nearbyBook.pending.isEmpty)
precondition(nearbyBook.people([nearbyIncoming,otherNearby]).map(\.id) == ["c/c3"])
nearbyBook.update([])
precondition(nearbyBook.pending.isEmpty && nearbyBook.accepted.isEmpty)
nearbyBook.update([["conversation_id":"c5","waiting":["kind":"request"],"actions":[["action":"decline_request"]]]])
precondition(nearbyBook.pending[0].allows("decline_request") && !nearbyBook.pending[0].allows("accept_request"))
precondition(!NearbyEntry.offers(["action":"accept_request", "arm":["seconds":4]], intent:"accept_request"))
precondition(!NearbyEntry.offers(["action":"send_request", "disabled":true], intent:"send_request"))
precondition(nearbyBook.people([["nearby_id":"n2", "action":["action":"send_request", "confirm":["title":"Confirm"]]]]).isEmpty)
print("Nearby invitation, pending, acceptance, chat, legacy and stale action tests passed")

let alert = vault.alertID(thread: "friend-a")
precondition(alert == vault.alertID(thread: "friend-a"))
precondition(alert != vault.alertID(thread: "friend-b"))
precondition(alert != other.alertID(thread: "friend-a"))
precondition(!alert.contains("friend-a"))

var historySearch = HistorySearch(conversation: localID, query: "  plans\n", paged: true)
let (firstHistorySearch, firstHistoryFields) = historySearch.begin()!
precondition(firstHistoryFields.text("query") == "plans" && firstHistoryFields.text("group_id") == groupID)
precondition(firstHistoryFields["conversation_id"] == nil && firstHistoryFields["offset"] == nil)
precondition(historySearch.begin() == nil)
let groupSearchHit: JSON = ["conversation_id":localID, "group_id":groupID, "message_id":"local-3",
                            "sender_label":"Ari", "excerpt":[["text":"plans", "match":true]]]
var foreignHit = groupSearchHit
foreignHit["group_id"] = "other-id"
foreignHit["message_id"] = "foreign"
historySearch.finish(UUID(), reply:nil)
precondition(historySearch.pending == firstHistorySearch)
historySearch.finish(firstHistorySearch, reply:["more":true, "results":[groupSearchHit,foreignHit]])
precondition(historySearch.more && historySearch.results.compactMap(\.id.message) == ["local-3"])
let (secondHistorySearch, secondHistoryFields) = historySearch.begin()!
precondition(secondHistoryFields["offset"] as? Int == 2)
var oldHit = groupSearchHit
oldHit["message_id"] = "local-1"
historySearch.finish(secondHistorySearch, reply:["more":false, "results":[groupSearchHit,oldHit]])
precondition(historySearch.results.compactMap(\.id.message) == ["local-3","local-1"] && historySearch.begin() == nil)
let groupWindow = HistorySearch.groupParams(group:groupID, message:"local-1")
precondition(groupWindow.text("message_id") == "local-1" && groupWindow.text("group_id") == groupID)
precondition(HistorySearch.groupParams(group:groupID, message:nil)["message_id"] == nil)
var anchored: JSON = ["group_id":groupID, "title":"Trip", "state":"active", "has_later":true,
                      "highlight_item_id":"local-1", "messages":[
                        ["sender":"Ari", "message_id":"same", "history_id":"local-1", "text":"plans"],
                        ["sender":"Ari", "message_id":"same", "history_id":"local-2", "text":"other"]]]
let anchoredPage = GroupChat.snapshot(anchored)!
precondition(anchoredPage.text("highlight_item_id") == "local-1" && anchoredPage.flag("has_later"))
precondition(anchoredPage.rows("items").map { $0.text("item_id") } == ["local-1","local-2"])
precondition(anchoredPage.rows("items").map { $0.flag("highlighted") } == [true,false])
anchored["highlight_item_id"] = "same"
precondition(GroupChat.snapshot(anchored)!.text("highlight_item_id").isEmpty)
var directHistory = HistorySearch(conversation:"direct", query:"plans", paged:false)
let (directSearch, directSearchFields) = directHistory.begin()!
precondition(directSearchFields.text("conversation_id") == "direct" && directSearchFields["group_id"] == nil)
directHistory.finish(directSearch, reply:nil)
precondition(directHistory.problem != nil && directHistory.begin() != nil)
var oversizedHistory = HistorySearch(conversation:localID, query:String(repeating:"🌻",count:101), paged:true)
precondition(oversizedHistory.begin() == nil && oversizedHistory.problem != nil)
print("Group history search, scoped pagination, duplicate identities, highlighting and retry checks passed")
var globalHistory = HistorySearch(conversation:nil, query:"plans", paged:true)
let (globalToken, globalFields) = globalHistory.begin()!
precondition(globalFields.flag("include_groups") && globalFields["conversation_id"] == nil && globalFields["group_id"] == nil)
let directHit: JSON = ["conversation_id":"direct", "message_id":"local-3"]
globalHistory.finish(globalToken, reply:["results":[groupSearchHit,directHit],"more":true,"next_offset":5])
precondition(globalHistory.results.map(\.id.conversation) == [localID, "direct"])
precondition(globalHistory.begin()?.1["offset"] as? Int == 5)
print("Mixed global search, cross-conversation IDs and filtered offsets passed")

let directInfoItem: JSON = ["kind":"message", "item_id":"msg-a"]
let directInfo = MessageInfo.Request(conversation:"direct", item:directInfoItem)!
precondition(directInfo.fields.text("message_id") == "msg-a" && directInfo.fields["group_id"] == nil)
precondition(MessageInfo.Request(conversation:localID, item:directInfoItem) == nil)
let groupInfo = MessageInfo.Request(conversation:localID, item:anchoredPage.rows("items")[0])!
precondition(groupInfo.fields.text("message_id") == "local-1" && groupInfo.fields.text("group_id") == groupID)
precondition(groupInfo.fields["conversation_id"] == nil)
let sampleInfo = MessageInfo(["route":"bluetooth", "hops":2])
precondition(!sampleInfo.forwarded && sampleInfo.route == "Bluetooth" && sampleInfo.hops == 2)
precondition(MessageInfo([:]).route == "Unknown")
for value: Any in [0, -1, 8, 255, "1", NSNumber(value:true), 1.25, 2.0, NSNull()] {
    precondition(MessageInfo(["route":"bluetooth","hops":value]).hops == nil)
}
let validCounts: [String: Set<Int>] = [
    "lan":[1], "internet":[1], "p2p_wifi":[1], "mailbox":[2], "relay":[2,3],
    "bluetooth":Set(1...7), "mixed":Set(1...7), "unknown":[], "unrecognized":[], "":[]
]
for (key, valid) in validCounts {
    for count in 0...8 {
        let encoded = try! JSONSerialization.data(withJSONObject:["route":key,"hops":count])
        let decoded = try! JSONSerialization.jsonObject(with:encoded) as! JSON
        precondition(MessageInfo(decoded).hops == (valid.contains(count) ? count : nil))
        precondition(MessageInfo(["route":key, "hops":count, "forwarded":true]).hops == nil)
        precondition(MessageInfo(["route":key, "hops":count, "prior_route":"lan"]).hops == nil)
    }
}
precondition(MessageInfo(["route":"unrecognized","hops":3]) == MessageInfo([:]))
precondition(MessageInfo(["hops":3]) == MessageInfo([:]))
print("Transport-specific hop counts and unknown route suppression passed")
var unseenPage = anchoredPage
unseenPage["unread_count"] = 2
precondition(GroupChat.readThrough(unseenPage,id:localID) == nil)
unseenPage["has_later"] = false
precondition(GroupChat.readThrough(unseenPage,id:"direct") == nil)
precondition(GroupChat.readThrough(unseenPage,id:localID) == "local-2")
unseenPage["unread_count"] = 0
precondition(GroupChat.readThrough(unseenPage,id:localID) == nil)
print("Validated local route and bounded read-through tests passed")

let sealedCursor = vault.groupAlertCursor(thread: localID, history: "h123456")!
precondition(vault.groupHistoryID(thread: localID, cursor: sealedCursor) == "h123456")
precondition(vault.groupHistoryID(thread: localID, cursor: sealedCursor + "A") == nil)
precondition(vault.groupHistoryID(thread:"group:" + String(repeating:"b",count:32), cursor: sealedCursor) == nil)
precondition(other.groupHistoryID(thread: localID, cursor: sealedCursor) == nil)
precondition(vault.groupAlertCursor(thread:localID,history:"h-1") == nil)
precondition(vault.groupAlertCursor(thread:"direct",history:"h3") == nil)
print("Group notification sealed cursors are scoped to the device and thread")

let fileDetails = MessageInfo.Request(conversation:"friend", item:["kind":"transfer", "item_id":"file-ref"])
precondition(fileDetails?.fields.text("message_id") == "file-ref")
precondition(MessageInfo.Request(conversation:"friend", item:["kind":"transfer", "transfer_id":"opaque"]) == nil)
precondition(fileDetails?.fields["offset"] == nil)
let forwardedInfo = MessageInfo(["route":"lan","forwarded":true])
precondition(forwardedInfo.forwarded && forwardedInfo.route == "Local network" && forwardedInfo.hops == nil)
precondition(MessageInfo(["route":"lan", "forwarded":true, "hops":2]) == forwardedInfo)
precondition(MessageInfo(["route":"p2p_wifi", "hops":1]).route == "Peer-to-peer Wi-Fi")
precondition(MessageInfo(["route":"mixed"]).route == "Multiple routes")

// A reply from an older helper may contain arbitrary metadata, including a
// previous link, a combined count and pagination. None can enter UI state.
let legacyInfo: JSON = ["route":"lan","prior_route":"bluetooth","hops":2,
                        "nodes":[["name":"PrivateSender", "info":"TCP", "address":"192.0.2.5"]],
                        "next_offset":32, "message":"PrivateSender", "debug":true]
precondition(MessageInfo(legacyInfo) == forwardedInfo)
precondition(MessageInfo(["route":"lan","prior_route":NSNull(),"hops":1]) == forwardedInfo)
precondition(MessageInfo(["route":"bluetooth","hops":2,"nodes":[["name":"PrivateSender"]]]) == sampleInfo)
precondition(MessageInfo(["route":"PrivateSender 192.0.2.5"]) == MessageInfo([:]))
precondition(Set(Mirror(reflecting: MessageInfo(legacyInfo)).children.compactMap(\.label))
             == ["route", "forwarded", "hops"])
print("File Info, final-link privacy and legacy metadata rejection passed")

for forwarded in [true, false] {
    let reply: JSON = forwarded ? ["route":"lan","forwarded":true] : ["route":"lan","hops":1]
    precondition(matchesLocalDelivery(reply, forwarded:forwarded))
    precondition(!matchesLocalDelivery(reply, forwarded:!forwarded))
    for key in ["nodes", "address", "name", "prior_route", "next_offset", "message_id", "debug"] {
        var legacy = reply
        legacy[key] = NSNull()
        precondition(!matchesLocalDelivery(legacy, forwarded:forwarded))
    }
}
precondition(!matchesLocalDelivery(["route":"lan","forwarded":1], forwarded:true))
precondition(!matchesLocalDelivery(["route":"lan","forwarded":true,"hops":1], forwarded:true))
print("Exact local helper response schemas reject legacy fields in both delivery modes")

do {
    let choices = ChatChoice.available([
        ["conversation_id":"you","title":"Saved"],
        ["conversation_id":"direct","title":"Ari","subtitle":"Hidden preview","blocked":false,"drop_label":"Send"],
        ["conversation_id":localID,"title":"Night sky","subtitle":"Group excerpt","group_state":"active"],
        ["conversation_id":"excluded","title":"Sam","subtitle":"Unselected preview"],
        ["conversation_id":"blocked","blocked":true],
        ["conversation_id":"direct","title":"Duplicate"]
    ])
    let book = FolderBook(["revision":3, "can_undo":false,
                           "folders":[["id":"stable","name":"Work","chat_ids":["direct",localID]]]])!
    precondition(choices.count == 3 && choices[1].isGroup && choices[0].matches("ari"))
    precondition(ChatFolder.title("  ") == nil && ChatFolder.title(String(repeating:"x",count:81)) == nil)
    precondition(FolderBook.edits(book.folders.first,name:"Office",ids:[localID]).map { $0.text("op") } == ["rename","set"])
    precondition(FolderBook.edits(nil,name:" Work ",ids:["direct",localID]).first?.text("name") == "Work")
    let turns = (0..<15).map { AssistantTurn(outgoing:$0.isMultiple(of:2),text:"Text \($0)") }
    func agent(scope: AssistantContext = AssistantContext()) -> AssistantProfile {
        AssistantProfile(["id":"agent-1","version":3,"name":"Example","model":"openai/gpt-4.1-mini","grant":scope.grant])!
    }
    func frozen(_ ids: Set<String>, titles: Bool = false, excerpts: Bool = false, folders: Bool = false) -> AssistantRequest? {
        AssistantRequest(prompt:"Organize",agent:agent(),account:"account",book:book,
                         once:AssistantContext(selected:ids,titles:titles,excerpts:excerpts,folders:folders,history:true),
                         choices:choices,history:turns,options:AssistantControl.allCases)
    }
    let durable = AssistantContext(selected:["direct"],excerpts:true)
    let once = AssistantContext(selected:[localID],titles:true)
    let mixedConsent = AssistantRequest(prompt:"Organize",agent:agent(scope:durable),account:"account",book:book,
                                       once:once,choices:choices,history:turns,options:AssistantControl.allCases)!
    let entries = mixedConsent.fields.rows("chats")
    precondition(entries[0].text("title").isEmpty && entries[0].text("excerpt") == "Hidden preview")
    precondition(entries[1].text("title") == "Night sky" && entries[1]["excerpt"] == nil)
    precondition(mixedConsent.fields.rows("history").isEmpty && mixedConsent.fields.text("agent_id") == "agent-1")
    precondition(mixedConsent.fields["agent_version"] as? Int == 3 && mixedConsent.fields["ticket"] == nil)
    let all = AssistantContext(all:true,titles:true)
    let scoped = AssistantRequest(prompt:"Organize",agent:agent(scope:all),account:"account",book:book,
                                 once:AssistantContext(),choices:choices,history:turns,options:[])!
    precondition(scoped.fields.rows("chats").count == 2)
    let scope = AssistantContext(folderIDs:["stable"])
    precondition(scope.resolved(in:book,choices:choices) == ["direct",localID])
    let deleted = FolderBook(["revision":4,"folders":[JSON](),"can_undo":false])!
    precondition(scope.resolved(in:deleted,choices:choices).isEmpty)
    precondition(AssistantPlan(["reply":"Hi","actions":[],"controls":[],"ticket":"other"],request:scoped,ticket:"expected") == nil)
    precondition(AssistantPlan(["reply":"Hi","actions":[],"controls":[],"ticket":"expected"],request:scoped,ticket:"expected") != nil)
    print("Per-agent field unions, retired folder, unapproved history and ticket mismatch checks passed")
    let blank = frozen(["direct",localID])!
    precondition(blank.fields.rows("chats").count == 2)
    let frozenFields = try JSONSerialization.data(withJSONObject:blank.fields,options:.sortedKeys)
    let localNames = blank.fields.rows("chats").compactMap { blank.titles[$0.text("id")] }
    precondition(localNames == ["Ari","Night sky"])
    let afterReveal = try JSONSerialization.data(withJSONObject:blank.fields,options:.sortedKeys)
    precondition(frozenFields == afterReveal && !localNames.contains { frozenFields.range(of:Data($0.utf8)) != nil })
    precondition(AssistantContext().accessDetails.isEmpty)
    precondition(AssistantContext(folders:true).accessDetails == "All folder names and selected memberships")
    precondition(scope.accessDetails.contains("1 folder, including future chats"))
    precondition(all.accessDetails.contains("All eligible chats, including future chats"))
    precondition(durable.accessDetails.contains("Anonymous labels · Latest previews"))
    precondition(!durable.accessDetails.contains("Chat titles") && !all.accessDetails.contains("Latest previews"))
    print("On-device name reveal and ongoing access scope checks passed")
    precondition(blank.fields.rows("chats").allSatisfy { $0.text("title").isEmpty && $0["excerpt"] == nil })
    precondition(!blank.fields.flag("share_folders") && blank.fields.rows("history").count == 12)
    precondition(frozen(["unknown"]) == nil && frozen(["blocked"]) == nil)
    precondition(!blank.current(account:"another",book:book,choices:choices))
    precondition(!blank.current(account:"account",book:book,choices:Array(choices.dropFirst())))
    precondition(frozen(["direct"],titles:true)!.fields.rows("chats").first?["excerpt"] == nil)
    let grant = frozen(["direct"],excerpts:true)!.fields.rows("chats")
    precondition(grant.count == 1 && grant.first?.text("excerpt") == "Hidden preview" && grant.first?.text("title") == "")
    let remove: JSON = ["op":"remove","folder_id":"stable","chat_ids":[localID]]
    precondition(blank.reviewFolder(remove) == nil)
    precondition(frozen([localID],folders:true)!.reviewFolder(remove)?.contains("Night sky") == true)
    precondition(blank.reviewFolder(["op":"setting","key":"hops","value":"3","before":4,"label":"Hops · 3"]) == "Hops · 3")
    func command(_ key: String, _ ids: [String] = [], _ text: String = "") -> AssistantInstruction? {
        AssistantInstruction(["id":key,"chat_ids":ids,"value":text],request:blank)
    }
    precondition(command("send_message",["direct"],"Unsafe") == nil && command("call",["direct"])?.opens == true)
    precondition(command("archive",["excluded"]) == nil && command("theme",[],"unexpected") == nil)
    precondition(command("settings",["direct"]) == nil && command("draft",["direct",localID],"Text") == nil)
    precondition(AssistantPlan(["reply":"Hi","actions":[remove],"controls":[],"ticket":"test"],request:blank,ticket:"test") == nil)
    precondition(AssistantPlan(["reply":"Hi","actions":[],"controls":[["id":"arbitrary"]],"ticket":"test"],request:blank,ticket:"test") == nil)
    let suite = "sz.organizer.tests." + UUID().uuidString
    let prefs = UserDefaults(suiteName:suite)!
    defer { prefs.removePersistentDomain(forName:suite) }
    var before = ChatState()
    before.toggleArchive("direct")
    before.update(Draft(body:"Manual draft"),in:localID)
    var edited = before
    edited.applyAssistant([command("pin",["direct"])!,command("draft",[localID],"Proposed")!,
                           command("theme",[],"night")!,command("sounds",[],"off")!],defaults:prefs)
    precondition(edited.pinned.contains("direct") && edited.drafts[localID]?.body == "Proposed")
    precondition(prefs.string(forKey:"appearance") == "Night" && !prefs.bool(forKey:"messageSounds"))
    let encoded = try JSONEncoder().encode(edited)
    var loaded = try JSONDecoder().decode(ChatState.self,from:encoded)
    loaded.applyAssistant([command("theme",[],"sunset")!],defaults:prefs)
    loaded.undoAssistant(defaults:prefs)
    precondition(loaded == before && prefs.string(forKey:"appearance") == "System" && prefs.bool(forKey:"messageSounds"))
    edited.togglePin("direct")
    edited.update(Draft(body:"Later manual edit"),in:localID)
    prefs.set("Day",forKey:"appearance")
    edited.undoAssistant(defaults:prefs)
    precondition(edited.drafts[localID]?.body == "Later manual edit" && edited.archived.isEmpty)
    precondition(prefs.string(forKey:"appearance") == "Day")
    let old = Data(#"{"archived":[],"drafts":{},"pinned":[]}"#.utf8)
    let priorVersion = try JSONDecoder().decode(ChatState.self,from:old)
    precondition(priorVersion.assistantUndo == nil)
    print("Folder selection, consent, allowlisted controls, repeated undo and later manual edits passed")

    let body: JSON = ["provider":["data_collection":"deny","require_parameters":true,"zdr":true],
                      "model":"fixture/model","stream":false,"response_format":["type":"json_schema"],
                      "messages":[["role":"user","content":"Hello"]]]
    let wire = try AssistantNetwork.request(body:body,key:"credential-only")
    precondition(wire.url?.absoluteString == "https://openrouter.ai/api/v1/chat/completions")
    precondition(wire.value(forHTTPHeaderField:"Authorization") == "Bearer credential-only")
    precondition(!String(decoding:wire.httpBody!,as:UTF8.self).contains("credential-only"))
    precondition(!wire.httpShouldHandleCookies && wire.httpMethod == "POST")
    precondition((try? AssistantNetwork.request(body:body,key:"bad\nkey")) == nil)
    precondition((try? AssistantNetwork.request(body:[:],key:"credential-only")) == nil)
    let truncated = Data(#"{"choices":[{"finish_reason":"length","message":{"content":"test"}}]}"#.utf8)
    precondition((try? AssistantNetwork.parse(truncated)) == nil)
    let response = Data(#"{"choices":[{"finish_reason":"stop","message":{"content":"test"}}]}"#.utf8)
    precondition((try? AssistantNetwork.parse(response)) == "test")
    print("OpenRouter request privacy and truncated-response rejection passed without sending any requests")
}

do {
    let left = AppRoom(app:"a:b",thread:"c")
    let right = AppRoom(app:"a",thread:"b:c")
    precondition(left.draftKey != right.draftKey)
    let app: JSON = ["app_id":"id","name":"Example","source":"example.demo","peer_id":"peer","linked":true,"unread":3]
    precondition(LinkedApp.directory(["apps":[app,app]]) == nil)
    precondition(LinkedApp.directory(["apps":[app]])?.first?.unread == 3)
    let draft = Draft(body:"A reply")
    let fields = left.reply(to:"current",draft:draft)!
    precondition(fields.text("app_id") == left.app && fields.text("thread_id") == left.thread)
    precondition(fields.text("event_id") == "current" && fields.text("text") == "A reply")
    precondition(fields.text("client_token").count == 32 && fields.text("client_token").allSatisfy(\.isHexDigit))
    precondition(left.reply(to:"current", draft:draft)?.text("client_token") == fields.text("client_token"))
    precondition(left.reply(to:"",draft:draft) == nil)
    func page(_ ids: [Int], more: Bool = false, target: String = "latest") -> JSON {
        let rows: [JSON] = ids.map { ["seq":$0,"text":"Reply","outgoing":true,"status":"submitted"] }
        return ["messages":rows,"more":more,"event_id":target,"can_reply":true]
    }
    var history = AppHistory()
    precondition(history.include(page([9]),before:0,searching:true))
    precondition(history.readThrough == nil && history.target.isEmpty)
    precondition(history.include(page([8,9],more:true),before:0,searching:false))
    precondition(!history.include(page([7,10]),before:8,searching:false))
    precondition(history.include(page([4,6],target:"stale"),before:8,searching:false))
    precondition(history.messages.map(\.id) == [4,6,8,9] && history.readThrough == 9 && history.target == "latest")
    precondition(history.include(page([9,11],more:true,target:"newest"),before:0,searching:false,refresh:true))
    precondition(history.messages.map(\.id) == [4,6,8,9,11] && !history.more && history.target == "newest")
    precondition(history.messages.last?.bubble.object("status").text("label") == "Submitted to app")
    for (state,label) in ["expired":"Reply expired","queued":"Queued","failed":"Failed","sent":"Sent","bogus":""] {
        precondition(AppEvent(["seq":1,"outgoing":true,"status":state])?.bubble.object("status").text("label") == label)
    }
    print("App directory, isolated drafts, exact reply target, pagination, filtered read safety and status checks passed")
}
