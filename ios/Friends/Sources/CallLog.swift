import SwiftUI

/// What happened in the last calls, so that one that went wrong can be understood afterwards. Holds no names, no IDs
/// and nothing that was said. It leaves this device only if the person sends it.
final class CallLog: ObservableObject {
    static let shared = CallLog()
    @Published private(set) var lines: [String]
    private let file = URL.applicationSupportDirectory.appendingPathComponent("calls.log")
    private let clock: DateFormatter = {
        let clock = DateFormatter()
        clock.locale = Locale(identifier:"en_US_POSIX")
        clock.dateFormat = "yyyy-MM-dd HH:mm:ss.S"
        return clock
    }()

    private init() {
        lines = ((try? String(contentsOf:file,encoding:.utf8)) ?? "").split(separator:"\n").map(String.init)
    }

    /// On the main queue, like everything about calls.
    static func add(_ line: String) { shared.add(line) }

    private func add(_ line: String) {
        lines = (lines + [clock.string(from:Date()) + "  " + line]).suffix(200)
        try? FileManager.default.createDirectory(at:file.deletingLastPathComponent(),withIntermediateDirectories:true)
        // A call also comes in while the device is locked.
        try? Data(lines.joined(separator:"\n").utf8).write(to:file,options:[.atomic,.completeFileProtectionUntilFirstUserAuthentication])
    }

    func clear() {
        lines = []
        try? FileManager.default.removeItem(at:file)
    }
}

struct CallLogPage: View {
    @ObservedObject private var log = CallLog.shared
    @EnvironmentObject private var core: Friends

    var body: some View {
        List {
            // Above the lines, there can be 200 of them.
            Section {
                if log.lines.isEmpty { Words("No calls yet").foregroundStyle(Color.secondary) }
                else {
                    if core.supportsFeedback {
                        Button { Feedback.shared.take("My call went wrong.\n\n" + log.lines.suffix(60).joined(separator:"\n")) } label: {
                            Label("Send as feedback",systemImage:"paperplane").shown()
                        }
                    }
                    Button(role:.destructive) { log.clear() } label: { Label("Delete",systemImage:"trash").shown() }
                }
            } footer: {
                Words("The steps of your last calls, without names. If a call went wrong, sending them to us helps to find out why.")
            }
            if !log.lines.isEmpty {
                Section {
                    ForEach(Array(log.lines.enumerated().reversed()),id:\.offset) { _,line in
                        Text(verbatim:line).shown().font(.footnote.monospaced())
                    }
                }
            }
        }
        .screen("Call log").navigationBarTitleDisplayMode(.inline)
    }
}
