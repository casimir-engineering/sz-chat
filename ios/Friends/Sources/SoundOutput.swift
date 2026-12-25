import AVFoundation
import SwiftUI

/// Where the sound of a call can go. Chosen as in Telegram's ManagedAudioSession: by the preferred input and the override for the speaker.
struct SoundOutput: Identifiable, Equatable {
    enum Kind { case phone, wired, wireless, speaker }
    let id: String
    let name: String
    let kind: Kind
    var symbol: String {
        switch kind {
        case .phone: "iphone"
        case .wired, .wireless: "headphones"
        case .speaker: "speaker.wave.3.fill"
        }
    }

    private static let wireless: Set<AVAudioSession.Port> = [.bluetoothHFP,.bluetoothLE,.carAudio]
    private static let wired: Set<AVAudioSession.Port> = [.headphones,.headsetMic,.usbAudio]

    /// Without a headset this is only the phone and its speaker; an iPad has just the speaker.
    static func all(_ session: AVAudioSession = .sharedInstance()) -> [SoundOutput] {
        let inputs = session.availableInputs ?? []
        var found = inputs.filter { wireless.contains($0.portType) }.map { SoundOutput(id:$0.uid,name:$0.portName,kind:.wireless) }
        // While something is plugged in, the sound can't go to the phone itself.
        if let plug = (session.currentRoute.outputs + inputs).first(where:{ wired.contains($0.portType) }) {
            found.append(SoundOutput(id:"wired",name:plug.portName,kind:.wired))
        } else if UIDevice.current.userInterfaceIdiom == .phone { found.append(SoundOutput(id:"phone",name:"iPhone",kind:.phone)) }
        return found + [SoundOutput(id:"speaker",name:"Speaker",kind:.speaker)]
    }

    static func current(_ session: AVAudioSession = .sharedInstance()) -> SoundOutput? {
        let all = all(session)
        guard let port = session.currentRoute.outputs.first else { return nil }
        if port.portType == .builtInSpeaker { return all.last }
        // The two directions of a headset can have IDs with different endings.
        if wireless.contains(port.portType) { return all.first { $0.id == port.uid } ?? all.first { $0.name == port.portName } ?? all.first { $0.kind == .wireless } }
        return all.first { $0.kind == .wired } ?? all.first { $0.kind == .phone }
    }

    func use(_ session: AVAudioSession = .sharedInstance()) throws {
        if kind == .speaker { try session.overrideOutputAudioPort(.speaker); return }
        try session.overrideOutputAudioPort(.none)
        let input = session.availableInputs?.first {
            switch kind {
            case .wireless: $0.uid == id
            case .wired: Self.wired.contains($0.portType)
            default: $0.portType == .builtInMic
            }
        }
        try session.setPreferredInput(input)
    }
}

/// Speaker on and off, or the list of outputs as soon as there is a headset or a car.
struct SoundButton: View {
    @ObservedObject var phone: DirectCalls

    var body: some View {
        if phone.outputs.contains(where:{ $0.kind == .wireless || $0.kind == .wired }) {
            Menu {
                ForEach(phone.outputs) { output in
                    Button { phone.choose(output) } label: {
                        Label(output.name,systemImage:output == phone.output ? "checkmark" : output.symbol)
                    }
                }
            } label: { face(phone.output?.name ?? "Sound",phone.output?.symbol ?? "speaker.fill") }
                .accessibilityLabel("Sound output").accessibilityValue(phone.output?.name ?? "")
        } else {
            Button(action:phone.toggleSpeaker) { face("Speaker",phone.speaker ? "speaker.wave.3.fill" : "speaker.fill") }
                .accessibilityLabel("Speaker").accessibilityAddTraits(phone.speaker ? .isSelected : [])
        }
    }

    private func face(_ title: String, _ symbol: String) -> some View {
        VStack {
            Image(systemName:symbol).shown().font(.title2).frame(width:64,height:64)
                .background(phone.speaker ? Color.blue : .white.opacity(0.2),in:Circle())
            Text(verbatim:title).shown().font(.caption).lineLimit(1).frame(maxWidth:84)
        }
    }
}
