import Foundation

// Both LocalPair paths use LAN. Reject even empty legacy metadata or paging
// fields. Check the helper reply before the client strips untrusted details.
func matchesLocalDelivery(_ reply: JSON, forwarded: Bool) -> Bool {
    guard reply.text("route") == "lan" else { return false }
    let details = MessageInfo(reply)
    if forwarded {
        guard Set(reply.keys) == ["route", "forwarded"], let value = reply["forwarded"] as? NSNumber,
              CFGetTypeID(value) == CFBooleanGetTypeID() else { return false }
        return details.forwarded && details.hops == nil
    }
    return Set(reply.keys) == ["route", "hops"] && !details.forwarded && details.hops == 1
}
