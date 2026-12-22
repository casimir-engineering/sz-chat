import ReplayKit
import SwiftUI

/// Present the actual system control. Only a tap in Apple's picker can
/// authorize ReplayKit to collect samples from outside the app.
private struct SystemBroadcastButton: UIViewRepresentable {
    func makeUIView(context: Context) -> RPSystemBroadcastPickerView {
        let button = RPSystemBroadcastPickerView(frame:CGRect(x:0,y:0,width:66,height:66))
        button.preferredExtension = BroadcastWire.bundle
        button.showsMicrophoneButton = false
        return button
    }
    func updateUIView(_ view: RPSystemBroadcastPickerView, context: Context) {}
}

struct BroadcastPicker: View {
    let name: String
    let conference: Bool
    let cancel: () -> Void

    var body: some View {
        VStack(spacing:16) {
            Text("Share entire screen with " + name + "?").font(.title3.bold())
            Text(conference
                 ? "Everyone in the call, including later arrivals, may see other apps and notifications."
                 : "Other apps and notifications may be visible.")
            Text("App audio stays private. Your call microphone follows Mute.").font(.footnote)
            SystemBroadcastButton().frame(width:66,height:66)
                .background(Color.red.opacity(0.16),in:Circle())
                .accessibilityLabel("Open iOS broadcast picker")
            Text("Tap the broadcast button, then Start Broadcast.").font(.footnote)
            Button("Cancel",action:cancel)
        }
        .multilineTextAlignment(.center).padding().presentationDetents([.medium,.large])
    }
}
