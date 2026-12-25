import AVFoundation
import SwiftUI

extension Friends {
    /// A friend who can be called now.
    func callable(_ id: String) -> Bool {
        supportsCalls && GroupChat.rawID(id) == nil &&
            list.rows("rows").contains { $0.text("conversation_id") == id && ChatState.canForward($0,from:"") }
    }
}

extension DirectCalls {
    /// The camera is asked for before anybody's phone rings. It starts once they have answered.
    func startVideo(_ conversation: String) {
        guard current.state == .idle, !busy else { return }
        AVCaptureDevice.requestAccess(for:.video) { allowed in
            Task { @MainActor in
                guard allowed else {
                    Friends.shared.notice = "To make video calls, turn on SZ Chat in iPhone Settings → Privacy & Security → Camera. You can make a voice call without it."
                    return
                }
                // The question of iOS is still closing.
                for _ in 0..<40 where self.covered { try? await Task.sleep(for:.milliseconds(50)) }
                guard !self.covered else { return }
                self.start(conversation,video:true)
            }
        }
    }
}

/// The two kinds of call, for a menu or a dialog.
struct CallChoices: View {
    let id: String
    var body: some View {
        Button { DirectCalls.shared.start(id) } label: { Label("Voice call",systemImage:"phone").shown() }
        Button { DirectCalls.shared.startVideo(id) } label: { Label("Video call",systemImage:"video").shown() }
    }
}

/// A call in the chat, as a message of the one who called. A tap offers to call again.
struct CallLine: View {
    let item: JSON
    let chat: String?
    @ObservedObject private var core = Friends.shared
    @ObservedObject private var phone = DirectCalls.shared
    @State private var asking = false
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let call = item.object("call")
        let outgoing = call.flag("outgoing"), missed = call.flag("missed"), video = call.flag("video")
        let dark = scheme == .dark
        let name = core.list.rows("rows").first { $0.text("conversation_id") == chat }?.text("title") ?? ""
        let again = chat.map(core.callable) == true && phone.current.state == .idle
        HStack {
            if outgoing { Spacer(minLength:38) }
            Button { asking = true } label: {
                HStack(spacing:12) {
                    Image(systemName:outgoing ? "phone.arrow.up.right" : "phone.arrow.down.left").shown()
                        .foregroundStyle(missed ? Color.red : .accentColor)
                    VStack(alignment:.leading,spacing:2) {
                        Text(verbatim:item.text("text")).multilineTextAlignment(.leading)
                        if let at = (item["timestamp_ms"] as? NSNumber)?.doubleValue, at > 0 {
                            Text(Date(timeIntervalSince1970:at / 1000),format:.dateTime.hour().minute()).font(.caption2).foregroundStyle(.secondary)
                        }
                    }
                    Image(systemName:video ? "video.fill" : "phone.fill").shown().foregroundStyle(.tint)
                }
                .foregroundStyle(Color.primary)
                .padding(.horizontal,14).padding(.vertical,9)
                .background(Color(uiColor:outgoing ? UIColor(rgb:dark ? 0x23547e : 0xd9fdd3) : UIColor(rgb:dark ? 0x263141 : 0xffffff)),
                            in:RoundedRectangle(cornerRadius:16))
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain).allowsHitTesting(again)
            .accessibilityHint(again ? "Calls again" : "")
            .confirmationDialog(name.isEmpty ? "Call again?" : "Call \(name)?",isPresented:$asking,titleVisibility:.visible) {
                if let chat { CallChoices(id:chat) }
                Button("Cancel",role:.cancel) {}
            }
            if !outgoing { Spacer(minLength:38) }
        }
    }
}
