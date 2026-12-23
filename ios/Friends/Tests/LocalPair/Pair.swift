import Foundation
import UserNotifications

#if !targetEnvironment(simulator)
  #error("Test only")
#endif

@MainActor enum Pair {
  static var timer: Timer?
  static var last = ""
  static var reply: JSON = [:]

  static func start() {
    guard timer == nil else { return }
    timer = Timer.scheduledTimer(withTimeInterval: 0.25, repeats: true) { _ in
      MainActor.assumeIsolated { tick() }
    }
  }
  static func tick() {
    let core = Friends.shared
    let base = FileManager.default.temporaryDirectory
    let rows = core.list.rows("rows").filter { $0.text("conversation_id") != "you" }
    let peers = core.nearby.rows("people").filter { $0.text("title").hasPrefix("PairTest") }
    let items = core.chat.rows("items").filter { $0.text("text").hasPrefix("PairTest") }
    let groups = core.groupRows.filter { $0.text("title") == "PairTestRoom" }
    let group = groups.first?.text("conversation_id") ?? ""
    let result: JSON = [
      "groups": groups.count, "groupState": core.chat.text("group_state"),
      "unread": groups.first?["unread_count"] as? Int ?? 0,
      "audience": core.chat.text("audience_label"),
      "ready": core.ready, "last": last, "result": reply,
      "peers": peers.map { $0.text("title") },
      "rows": rows.map { $0.text("title") },
      "code": core.chat.object("request").text("comparison_code"),
      "canSend": core.chat.object("composer").flag("enabled"),
      "route": rows.first?.object("route").text("method") ?? "",
      "messages": items.map { $0.text("text") },
      "debug": core.settings.object("mesh").flag("debug"),
    ]
    try? JSONSerialization.data(withJSONObject: result).write(
      to: base.appendingPathComponent("pair-out"), options: .atomic)
    let inbox = base.appendingPathComponent("pair-in")
    guard core.ready, let data = try? Data(contentsOf: inbox),
      let input = try? JSONSerialization.jsonObject(with: data) as? JSON
    else { return }
    try? FileManager.default.removeItem(at: inbox)
    let token = input.text("token")
    let value = input.text("value")
    let op = input.text("op")
    func done(_ d: JSON = [:]) {
      last = token
      reply = d
    }
    func call(_ kind: String, _ fields: JSON = [:]) {
      core.call(kind, fields, failure: { e in done(["error": e.text("code")]) }) { r in
        var facts: JSON = [:]
        if kind == "message_info" {
          facts = [
            "route": r.text("route"), "hops": r["hops"] as? Int ?? -1,
            "nodes": r.rows("nodes").count,
            "addresses": r.rows("nodes").filter { !$0.text("address").isEmpty }.count,
          ]
          if fields["group_id"] != nil {
            facts["prior"] = r.text("prior_route")
            facts["nodesInOrder"] = r.rows("nodes").map { $0.text("name") }
            facts["author"] = r.rows("nodes").first?.text("info") == "Author"
            facts["display"] =
              MessageInfo(r, debug: core.settings.object("mesh").flag("debug")).route
          }
        }
        done(facts)
      }
    }
    let id =
      op == "open" && !value.isEmpty
      ? rows.first(where: { $0.text("title") == value })?.text("conversation_id") ?? ""
      : core.chat.text("conversation_id")
    guard
      rows.count <= 2
        && rows.allSatisfy({ ["PairTestA", "PairTestB", "PairTestC"].contains($0.text("title")) })
    else {
      done(["error": "unexpected peer"])
      return
    }
    switch op {
    case "name" where value.hasPrefix("PairTest"): call("set_name", ["name": value])
    case "debug": call("set_mesh", ["debug": value == "yes"])
    case "quiet":
      UNUserNotificationCenter.current().requestAuthorization(options: [.provisional, .alert]) {
        allowed, _ in
        DispatchQueue.main.async {
          guard allowed else {
            done(["error": "notification authorization"])
            return
          }
          FriendsNotifications.shared.report(always: true)
          call("set_notifications", ["enabled": true, "preview": false])
        }
      }
    case "alerts":
      UNUserNotificationCenter.current().getDeliveredNotifications { notes in
        let valid = notes.allSatisfy {
          let content = $0.request.content
          return content.categoryIdentifier == "chat" && content.title == "SZ Chat"
            && content.body == "Open the app to see your updates." && content.sound == nil
            && content.userInfo.isEmpty && content.attachments.isEmpty
        }
        DispatchQueue.main.async { done(["alerts": notes.count, "private": valid]) }
      }
    case "create" where rows.count == 2 && groups.isEmpty:
      let keys = Set(rows.map { $0.text("conversation_id") })
      guard
        let creation = GroupChat.creation(
          "PairTestRoom", ids: keys, contacts: rows, token: UUID().uuidString)
      else {
        done(["error": "unexpected membership"])
        return
      }
      call("create_group", creation)
    case "room" where groups.count == 1:
      core.open(group)
      done()
    case "join" where groups.count == 1 && core.chat.text("group_state") == "invited":
      call("accept_group", ["group_id": String(group.dropFirst(6))])
    case "post" where id == group && !id.isEmpty && value.hasPrefix("PairTest"):
      call(
        "send_group_message",
        ["group_id": String(group.dropFirst(6)), "text": value, "client_token": UUID().uuidString])
    case "groupAlert" where groups.count == 1:
      UNUserNotificationCenter.current().getDeliveredNotifications { notes in
        DispatchQueue.main.async {
          let match = notes.filter { $0.request.content.categoryIdentifier == "group" }
          guard let request = match.first?.request, let vault = Friends.shared.vault,
            let token = request.content.targetContentIdentifier,
            let cursor = vault.groupHistoryID(thread: group, cursor: token)
          else {
            done(["alerts": 0])
            return
          }
          let privateAlert =
            request.content.title == "SZ Chat" && request.content.userInfo.isEmpty
            && request.content.body == "Open the app to see your updates."
            && request.content.sound == nil && request.identifier == vault.alertID(thread: group)
            && cursor == groups[0].text("latest_history_id")
          done(["alerts": match.count, "private": privateAlert])
        }
      }
    case "close":
      core.close()
      done()
    case "near":
      core.watchNearby(true)
      done()
    case "show": call("start_visibility")
    case "hide": call("stop_visibility")
    case "ask":
      guard let invited = peers.first(where: { $0.text("title") == value }) else {
        done(["error": "not found"])
        return
      }
      call("send_request", ["nearby_id": invited.text("nearby_id")])
    case "open" where !id.isEmpty:
      core.open(id)
      done()
    case "accept"
    where !id.isEmpty && !value.isEmpty
      && value == core.chat.object("request").text("comparison_code"):
      call("accept_request", ["conversation_id": id])
    case "send" where !id.isEmpty && value.hasPrefix("PairTest"):
      call(
        "send_message", ["conversation_id": id, "text": value, "client_token": UUID().uuidString])
    case "info" where !id.isEmpty:
      guard let row = items.first(where: { $0.text("text") == value }),
        let request = MessageInfo.Request(conversation: id, item: row)
      else {
        done(["error": "missing item"])
        return
      }
      call("message_info", request.fields)
    default: done(["error": "rejected"])
    }
  }
}
