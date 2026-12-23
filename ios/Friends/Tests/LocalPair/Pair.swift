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
      "apps": core.apps.count, "linked": core.linkedApps.count, "appUnread": core.linkedApps.reduce(0) { $0 + $1.unread },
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
          guard matchesLocalDelivery(r, forwarded: fields["group_id"] != nil) else {
            done(["error": "unexpected delivery summary"])
            return
          }
          let details = MessageInfo(r)
          facts = ["route": details.route, "hops": details.hops ?? -1, "forwarded": details.forwarded]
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
    case "appEvent" where !id.isEmpty && ["desk","notes"].contains(value):
      let event: JSON = [
        "kind":"event", "source":"pair.\(value)", "app_name":"Fixture \(value)", "event_id":"m1",
        "thread_id":"same", "thread":"Garden", "sender":"Ada", "can_reply":true,
        "timestamp_ms":Int(Date().timeIntervalSince1970 * 1000)
      ]
      let raw = String(decoding:try! JSONSerialization.data(withJSONObject:event),as:UTF8.self)
      call("send_message", ["conversation_id":id, "text":"PairTest · Ada\n\(value) orchids\nSZP2 " + raw,
                            "client_token":UUID().uuidString])
    case "appLink", "appUnlink":
      guard let app = core.apps.first(where:{ $0.source == "pair." + value }),
            app.linked == (op == "appUnlink"), !core.agentChoices.contains(where:{ $0.id == app.peer })
      else { done(["error":"unexpected app grant"]); return }
      core.syncApps(app)
      done()
    case "appRead", "appReply":
      guard let app = core.linkedApps.first(where:{ $0.source == "pair." + value }),
            !core.choices.contains(where:{ $0.id == app.peer }) else { done(["error":"carrier visible"]); return }
      core.call("plugin_threads",["app_id":app.id,"query":"orchids","offset":0],failure:{ _ in done(["error":"query"]) }) { r in
        guard r.rows("threads").count == 1, let row = r.rows("threads").first,
              let thread = AppThread(row,app:app.id), thread.matched, thread.title == "Garden",
              thread.preview.contains(value + " orchids") else { done(["error":"wrong app search"]); return }
        core.call("plugin_history",thread.id.fields,failure:{ _ in done(["error":"history"]) }) { r in
          var history = AppHistory()
          guard history.include(r,before:0,searching:false), history.messages.first?.bubble.text("text") == value + " orchids",
                history.target == "m1", let seq = history.readThrough else { done(["error":"wrong history"]); return }
          if op == "appRead" {
            var fields = thread.id.fields
            fields["seq"] = seq
            core.call("plugin_read",fields,failure:{ _ in done(["error":"read"]) }) { _ in
              core.refreshApps(now:true)
              done()
            }
          } else if let fields = thread.id.reply(to:history.target,draft:Draft(body:"PairTest private reply")) {
            core.call("plugin_reply",fields,failure:{ _ in done(["error":"reply"]) }) { r in
              if r.text("status") == "queued" { done() } else { done(["error":"missing queued status"]) }
            }
          } else { done(["error":"reply fields"]) }
        }
      }
    case "appInbox" where !id.isEmpty:
      core.call("plugin_requests",["peer_id":id,"source":"pair." + value],failure:{ _ in done(["error":"inbox"]) }) { r in
        let rows = r.rows("replies")
        let exact = rows.count == 1 && rows[0].text("thread_id") == "same" && rows[0].text("event_id") == "m1"
          && rows[0].text("text") == "PairTest private reply" && rows[0].text("reply_id").count == 32
        done(["count":rows.count,"exact":exact])
      }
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
