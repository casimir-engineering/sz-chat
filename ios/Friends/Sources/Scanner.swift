import AVFoundation
import PhotosUI
import SwiftUI
import VisionKit

extension View {
    /// `app`: to add an app. A code of any other kind is then most likely the wrong one of two.
    func scanButton(_ here: Bool = true, app: Bool = false) -> some View {
        toolbar {
            if here {
                ToolbarItem(placement:.topBarTrailing) {
                    Button { Friends.shared.scanningApp = app; Friends.shared.scanning = true } label: {
                        Label("Scan QR code",systemImage:"qrcode.viewfinder").shown()
                    }
                }
            }
        }
    }
}

enum ScanTarget: Equatable {
    case friend(String), app(String), channel(String), chat(String)
}

struct OpenedLink: Identifiable, Equatable {
    let id = UUID()
    let text: String
}

/// Reads any code SZ Chat understands. Nothing is sent or opened until the person taps.
struct Scanner: View {
    var opened: OpenedLink?
    /// Opened on this friend’s page, to check that it is really them.
    var friend: (id: String, name: String)?
    var app = false
    var finish: (ScanTarget) -> Void = { _ in }
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss
    @Environment(\.openURL) private var openURL
    @Environment(\.scenePhase) private var phase
    @State private var reading = ScanReading()
    @State private var unavailable = false
    @State private var code: ScanCode?
    @State private var check: ContactCheck?
    @State private var photo: PhotosPickerItem?
    @State private var problem = ""
    @State private var connecting = false
    @State private var failed = false
    @State private var known = Set<String>()
    @State private var copied = false

    var body: some View {
        NavigationStack {
            Group {
                switch code {
                case .app, .channel: if core.ready { question } else { ProgressView() }
                case .link where foreign, .unknown where foreign: Color.clear
                case .link(let url): link(url)
                case .unknown(let text): unknown(text)
                case .friend, nil: if let check { found(check) } else if opened == nil { camera }
                }
            }
            .screen("Scan QR code",title:opened == nil ? ScreenCover.own("Scan QR code") : "").navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement:.cancellationAction) { Button(words:"Close") { dismiss() } } }
        }
        .onChange(of:reading) { _,next in
            let codes = Set(next.codes)
            if code == nil, codes.count == 1, let text = codes.first { take(text,camera:true) }
        }
        .onAppear {
            // Another app may only ask for these two.
            guard code == nil, let opened else { return }
            switch ScanCode(opened.text) {
            case .app(let app): code = .app(app)
            case .channel(let channel): code = .channel(channel)
            default: code = .unknown("")
            }
        }
        .alert("This code is for another app",isPresented:Binding(get:{ foreign },set:{ if !$0 { restart() } })) {
            Button("OK") {}
        } message: { Text("Scan the code for SZ Chat on your computer.") }
        .onChange(of:phase) { _,value in if value == .background && code == nil { dismiss() } }
        .onChange(of:core.appRevision) { _,_ in openConnected() }
        .task(id:photo) { await readPhoto() }
    }

    /// While an app is being added, a link or a code SZ Chat doesn’t know isn’t offered to open or copy.
    private var foreign: Bool {
        guard app else { return false }
        switch code {
        case .link, .unknown: return true
        default: return false
        }
    }

    private func take(_ text: String, camera: Bool) {
        let next = ScanCode(text)
        guard case .friend(let id) = next else { code = friend == nil ? next : .unknown(""); return }
        if core.compares && core.ready {
            code = next
            ContactCheck.ask(text,raw:reading.raw[text],camera:camera,chat:friend?.id ?? "",core:core) { answer in
                guard code == next, check == nil else { return }
                if friend == nil, answer == nil || answer?.result == "new" { finish(.friend(answer?.friendsID.nonempty ?? id)) }
                // Somebody they know already, and nobody asked for a check: the chat, without a word.
                else if friend == nil, let answer, answer.result == "friend" { finish(.chat(answer.chat)) }
                else { check = answer ?? .failed }
            }
        } else if friend != nil {
            code = next
            check = .failed
        } else {
            finish(.friend(id))
            code = next
        }
    }

    private func found(_ check: ContactCheck) -> some View {
        ContactCheckPage(check:check) {
            if friend == nil && ["checked","unavailable"].contains(check.result) {
                Button(words:"Open chat") { finish(.chat(check.chat)) }.buttonStyle(.borderedProminent)
            } else if check.result == "checked" {
                Button(words:"Done") { dismiss() }.buttonStyle(.borderedProminent)
            }
            if !["checked","wrong"].contains(check.result) { Button(words:"Scan again") { restart() } }
        }
    }

    private func restart() {
        reading = ScanReading()
        problem = ""
        connecting = false
        failed = false
        copied = false
        check = nil
        code = nil
    }

    private func readPhoto() async {
        guard let item = photo else { return }
        problem = ""
        let data = try? await item.loadTransferable(type:Data.self)
        var result: ScanReading?
        if let data, data.count <= 40 * 1024 * 1024 {
            result = await Task.detached(priority:.userInitiated) { ScanReading(image:data) }.value
        }
        guard !Task.isCancelled, photo == item, code == nil else { return }
        photo = nil
        guard let result else { problem = "Couldn’t open that photo."; return }
        let codes = Set(result.codes)
        if codes.count == 1, let text = codes.first { take(text,camera:false) }
        else if codes.count > 1 { problem = "This photo has more than one code. Crop it to the one you want." }
        else if let id = result.friendsID { finish(.friend(id)) }
        else { problem = "No code found in this photo." }
    }

    @ViewBuilder private var camera: some View {
        if !unavailable && DataScannerViewController.isSupported {
            CameraRecognition(reading:$reading,unavailable:$unavailable)
                .safeAreaInset(edge:.bottom) {
                    VStack(spacing:12) {
                        let printed = friend == nil && reading.codes.isEmpty ? reading.friendsID : nil
                        Text(verbatim:printed ?? (Set(reading.codes).count > 1 ? "Move closer to the code you want." :
                                friend.map { "Ask \($0.name) to open My QR code in SZ Chat, then point the camera at it." } ??
                                "Point the camera at a QR code or a printed Friends ID."))
                            .multilineTextAlignment(.center)
                        if let printed {
                            Button(words:"Use Friends ID") { finish(.friend(printed)) }.buttonStyle(.borderedProminent)
                        }
                        if friend == nil { photoPicker }
                    }
                    .padding().frame(maxWidth:.infinity).background(.regularMaterial)
                }
        } else {
            let denied = AVCaptureDevice.authorizationStatus(for:.video) == .denied
            ContentUnavailableView {
                Label("Camera unavailable",systemImage:"camera").shown()
            } description: {
                Text(friend != nil ? denied ? "Allow the camera for SZ Chat in iPhone Settings." : "Try again in a moment." :
                        denied ? "Allow the camera for SZ Chat in iPhone Settings, or choose a photo of the code." :
                        "Choose a photo of the code.")
            } actions: {
                if denied, let settings = URL(string:UIApplication.openSettingsURLString) {
                    Button(words:"Open Settings") { openURL(settings) }.buttonStyle(.borderedProminent)
                }
                if friend == nil { photoPicker }
            }
        }
    }

    @ViewBuilder private var photoPicker: some View {
        PhotosPicker(selection:$photo,matching:.images) { Label("Choose photo",systemImage:"photo.on.rectangle").shown() }
            .disabled(photo != nil)
        if !problem.isEmpty { Text(problem).font(.footnote).multilineTextAlignment(.center) }
    }

    @ViewBuilder private var question: some View {
        if case .app(let app) = code { connection(app) }
        if case .channel(let channel) = code { reading(channel) }
    }

    private func reading(_ channel: ChannelCode) -> some View {
        ContentUnavailableView {
            VStack(spacing:14) {
                ChannelIcon(size:72)
                Text(verbatim:!core.supportsFeedback ? "Update SZ Chat to join \(channel.name)" :
                        failed ? "Couldn’t join \(channel.name)" : "Join \(channel.name)?")
            }
        } description: {
            if core.supportsFeedback && !failed { Words("You can read and write in this channel.") }
        } actions: {
            if core.supportsFeedback {
                Button(failed ? "Try again" : "Join") {
                    connecting = true
                    core.call("channel_add",["link":channel.link],showResultMessage:false,failure:{ _ in
                        connecting = false
                        failed = true
                    }) { finish(.channel($0.text("id"))) }
                }.buttonStyle(.borderedProminent).disabled(connecting)
                Button(words:"Cancel") { dismiss() }
            }
        }
    }

    @ViewBuilder private func connection(_ app: AppCode) -> some View {
        let current = core.connections.last { $0.source == app.source }
        let status = current?.status
        let ended = connecting && current?.ended == true
        ContentUnavailableView {
            VStack(spacing:14) {
                AppIcon(name:app.name,size:72)
                Text(verbatim:!core.supportsLinkedChats ? "Update SZ Chat to connect \(app.name)" :
                        failed || ended ? "Couldn’t connect \(app.name)" :
                        connecting ? "Connecting \(app.name)…" : "Connect \(app.name)?")
            }
        } description: {
            if core.supportsLinkedChats {
                if ended { Text(opened == nil ? "Show a new code there, then scan it." : "Get a new code there.") }
                else if opened == nil && connecting && status != .accepted && status != .connected { Words("Keep its code on screen until this finishes.") }
                else if !connecting && !failed { Words("Its chats will have their own tab. You can read and answer them here.") }
            }
        } actions: {
            if core.supportsLinkedChats {
                if ended && opened != nil {
                    Button(words:"Close") { dismiss() }
                } else if ended {
                    Button(words:"Scan again") { restart() }.buttonStyle(.borderedProminent)
                } else if connecting {
                    ProgressView()
                } else {
                    Button(failed ? "Try again" : "Connect") { connect(app) }.buttonStyle(.borderedProminent)
                    Button(words:"Cancel") { dismiss() }
                }
            }
        }
    }

    private func connect(_ app: AppCode) {
        guard !connecting else { return }
        connecting = true
        failed = false
        known = Set(core.linkedApps.map(\.id))
        core.connect(app) {
            connecting = false
            failed = true
        }
    }

    private func openConnected() {
        guard connecting, case .app(let app) = code,
              // The one just made is the last: the same app can be there from another computer already.
              let connection = core.connections.last(where:{ $0.source == app.source }), connection.status == .connected else { return }
        if !connection.app.isEmpty {
            if core.linkedApps.contains(where:{ $0.id == connection.app }) { finish(.app(connection.app)) }
            return
        }
        let matches = core.linkedApps.filter { $0.source == app.source }
        if let linked = matches.first(where:{ !known.contains($0.id) }) ?? matches.first { finish(.app(linked.id)) }
    }

    private func link(_ url: URL) -> some View {
        List {
            Text(verbatim:url.absoluteString).textSelection(.enabled)
            Button(words:"Open") { openURL(url); dismiss() }
            copyButton(url.absoluteString)
        }
    }

    private func unknown(_ text: String) -> some View {
        ContentUnavailableView {
            Label(opened == nil ? "SZ Chat can’t use this code." : "SZ Chat can’t open this link.",
                  systemImage:opened == nil ? "qrcode" : "link").shown()
        } actions: {
            if !text.isEmpty { copyButton(text) }
            if opened == nil { Button(words:"Scan again") { restart() } }
        }
    }

    private func copyButton(_ text: String) -> some View {
        Button(copied ? "Copied for 1 minute" : "Copy") {
            ScanClipboard.copy(.text(text))
            copied = true
        }
    }
}
