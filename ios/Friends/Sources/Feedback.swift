import PhotosUI
import SwiftUI
import UIKit

struct FeedbackDraft: Identifiable {
    let id = UUID()
    let screen: String
    let open: UIImage
    let hidden: UIImage
    /// Asked for during a call, so the form lies over it. A call that comes later shows over the form.
    let overCall: Bool
    /// Already written, by the Assistant.
    var words = ""
}

/// Takes the picture of the screen, with or without what people wrote, and holds the button's window.
final class Feedback: ObservableObject {
    static let shared = Feedback()
    @Published private(set) var hiding = false
    @Published var draft: FeedbackDraft? { didSet { place() } }
    @Published private(set) var covered = false
    private var window: FeedbackWindow?
    private var busy = false

    func attach() {
        guard window == nil, let scene = UIApplication.shared.connectedScenes.compactMap({ $0 as? UIWindowScene })
            .first(where:{ $0.activationState != .unattached }) else { return }
        let window = FeedbackWindow(windowScene:scene)
        window.backgroundColor = .clear
        window.rootViewController = UIHostingController(rootView:FeedbackLayer().environmentObject(Friends.shared)
            .modifier(AppearanceModifier()))
        window.rootViewController?.view.backgroundColor = .clear
        self.window = window
        place()
        window.isHidden = false
    }

    /// The button is above everything, also a call. What it opens leaves room for a call that comes in.
    func place() {
        let under = AppLock.shared.locked || (draft.map { !$0.overCall } ?? (Friends.shared.openedLink != nil))
        window?.windowLevel = .normal + (under ? 0.5 : 1.5)
        window?.windowScene?.quietBelow()
    }

    func active(_ value: Bool) { covered = !value }

    /// The app and, over it, a call.
    private var windows: [UIWindow] {
        (window?.windowScene?.windows ?? []).filter {
            ($0.windowLevel == .normal || $0 is CallWindow) && $0.rootViewController != nil && !$0.isHidden
        }.sorted { $0.windowLevel < $1.windowLevel }
    }

    func take(_ words: String = "") {
        let windows = windows
        guard !busy, draft == nil, let window, !windows.isEmpty else { return }
        busy = true
        let open = Self.draw(windows,covers:[])
        // The covered screen is drawn behind this still picture, so nothing flickers.
        let still = windows.compactMap { $0.snapshotView(afterScreenUpdates:false) }
        for (index,view) in still.enumerated() { window.insertSubview(view,at:index) }
        hiding = true
        Task { @MainActor in
            var reading = ScreenCover.Reading()
            for _ in 0..<8 {
                try? await Task.sleep(for:.milliseconds(80))
                reading = ScreenCover.read(windows)
                if reading.ready { break }
            }
            let hidden = Self.draw(windows,covers:reading.covers)
            hiding = false
            takeKeyboard()
            draft = FeedbackDraft(screen:reading.screen,open:open,hidden:hidden,overCall:windows.contains { $0 is CallWindow },words:words)
            try? await Task.sleep(for:.milliseconds(120))
            still.forEach { $0.removeFromSuperview() }
            busy = false
        }
    }

    /// What is typed next belongs to the sheet, never to the chat behind it.
    func takeKeyboard() {
        windows.forEach { $0.endEditing(true) }
        window?.makeKey()
    }

    func closed() { windows.last { ($0 as? CallWindow)?.sharing != true }?.makeKey() }

    private static func draw(_ windows: [UIWindow], covers: [CGRect]) -> UIImage {
        let window = windows[0]
        let format = UIGraphicsImageRendererFormat()
        format.scale = min(window.screen.scale,2)
        format.opaque = true
        return UIGraphicsImageRenderer(bounds:window.bounds,format:format).image { _ in
            for layer in windows { layer.drawHierarchy(in:window.bounds,afterScreenUpdates:true) }
            UIColor.systemGray3.resolvedColor(with:window.traitCollection).setFill()
            for cover in covers { UIBezierPath(roundedRect:cover.insetBy(dx:-1,dy:-1),cornerRadius:5).fill() }
        }
    }

    /// "iPhone17,3"
    static let device: String = {
        if let simulated = ProcessInfo.processInfo.environment["SIMULATOR_MODEL_IDENTIFIER"] { return simulated }
        var info = utsname()
        uname(&info)
        return withUnsafeBytes(of:info.machine) { String(decoding:$0.prefix { $0 != 0 },as:UTF8.self) }
    }()

    /// Small enough for the 2 MB an item can have.
    static func save(_ image: UIImage) -> URL? {
        guard let data = [0.8,0.6,0.4,0.2].lazy.compactMap({ image.jpegData(compressionQuality:$0) })
            .first(where:{ $0.count < 1_800_000 }) else { return nil }
        let folder = PrivateMedia.root.appendingPathComponent("Screenshot",isDirectory:true)
        let file = folder.appendingPathComponent(UUID().uuidString + ".jpg")
        do {
            try FileManager.default.createDirectory(at:folder,withIntermediateDirectories:true)
            try data.write(to:file,options:[.atomic,.completeFileProtection])
            return file
        } catch { return nil }
    }
}

/// Covers everything that is not SZ Chat's own while the picture is taken.
struct FeedbackCover: ViewModifier {
    @ObservedObject private var feedback = Feedback.shared
    func body(content: Content) -> some View { content.redacted(reason:feedback.hiding ? .placeholder : []) }
}

/// Above the app and whatever sheet it shows, so it also asks about opened links. Only the tab, or an open sheet, takes touches.
private final class FeedbackWindow: UIWindow {
    static var tab = CGRect.zero
    override func point(inside point: CGPoint, with event: UIEvent?) -> Bool {
        rootViewController?.presentedViewController != nil || Self.tab.contains(point)
    }
}

private struct FeedbackLayer: View {
    @EnvironmentObject private var core: Friends
    @ObservedObject private var feedback = Feedback.shared
    @AppStorage("feedbackButton") private var enabled = true
    @AppStorage("feedbackButtonHeight") private var height = 0.62
    @State private var dragging: Double?
    @State private var keyboard: CGFloat = 0

    var body: some View {
        GeometryReader { space in
            let all = space.size.height + space.safeAreaInsets.top + space.safeAreaInsets.bottom
            let top = space.safeAreaInsets.top + 100
            // Clear of a message field at the bottom.
            let bottom = max(top,all - max(keyboard,space.safeAreaInsets.bottom) - 100)
            let y = min(max((dragging ?? height) * all,top),bottom)
            if enabled && core.supportsFeedback && !feedback.covered {
                Image(systemName:"exclamationmark.bubble.fill").font(.system(size:13,weight:.semibold))
                    .foregroundStyle(.white).frame(width:24,height:46)
                    .background(TintShapeStyle.tint.opacity(0.85),in:UnevenRoundedRectangle(topLeadingRadius:12,bottomLeadingRadius:12))
                    .frame(width:44,height:64,alignment:.trailing).contentShape(Rectangle())
                    .onTapGesture { feedback.take() }
                    .gesture(DragGesture(coordinateSpace:.global)
                        .onChanged { dragging = min(max($0.location.y,top),bottom) / all }
                        .onEnded { _ in height = dragging ?? height; dragging = nil })
                    .accessibilityElement().accessibilityLabel("Send feedback").accessibilityAddTraits(.isButton)
                    .accessibilityAction { feedback.take() }
                    .onGeometry { FeedbackWindow.tab = $0 }
                    .position(x:space.size.width - 22,y:y)
                    .onDisappear { FeedbackWindow.tab = .zero }
            }
        }
        .ignoresSafeArea()
        .onReceive(NotificationCenter.default.publisher(for:UIResponder.keyboardWillChangeFrameNotification)) { note in
            let frame = note.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? CGRect ?? .zero
            withAnimation(.easeOut(duration:0.25)) { keyboard = max(0,UIScreen.main.bounds.height - frame.minY) }
        }
        .onChange(of:core.openedLink) { _,link in
            feedback.place()
            if link != nil { feedback.takeKeyboard() }
        }
        .sheet(item:sheet,onDismiss:feedback.closed) {
            switch $0 {
            case .feedback(let draft): FeedbackSheet(draft:draft)
            case .link(let link):
                Scanner(opened:link) { core.openedTarget = $0; core.openedLink = nil }
                    .overlay { if feedback.covered { Color(uiColor:.systemBackground).ignoresSafeArea() } }
            }
        }
    }

    private enum Sheet: Identifiable {
        case feedback(FeedbackDraft), link(OpenedLink)
        var id: UUID {
            switch self {
            case .feedback(let draft): draft.id
            case .link(let link): link.id
            }
        }
    }

    /// A link waits until feedback being written is sent or closed.
    private var sheet: Binding<Sheet?> {
        Binding(get:{ feedback.draft.map(Sheet.feedback) ?? core.openedLink.map(Sheet.link) },set:{
            guard $0 == nil else { return }
            if feedback.draft != nil { feedback.draft = nil } else { core.openedLink = nil }
        })
    }
}

private extension View {
    func onGeometry(_ use: @escaping (CGRect) -> Void) -> some View {
        background(GeometryReader { box in
            let frame = box.frame(in:.global)
            Color.clear.onChange(of:frame,initial:true) { _,next in use(next) }
        })
    }
}

private struct FeedbackSheet: View {
    let draft: FeedbackDraft
    @EnvironmentObject private var core: Friends
    @ObservedObject private var feedback = Feedback.shared
    @Environment(\.dismiss) private var dismiss
    @State private var text = ""
    @State private var picture = true
    @State private var hide = true
    @State private var contact = false
    @State private var sending = false
    @State private var sent = false
    @State private var failed = false
    /// The person's own screenshot. Nothing can be hidden in it.
    @State private var own: UIImage?
    @State private var picking = false
    @State private var picked: PhotosPickerItem?
    @State private var unreadable = false

    init(draft: FeedbackDraft) {
        self.draft = draft
        _text = State(initialValue:String(draft.words.prefix(8000)))
    }

    private var hidden: Bool { hide && own == nil }
    private var image: UIImage? { picture ? own ?? (hide ? draft.hidden : draft.open) : nil }
    private var words: String { text.trimmingCharacters(in:.whitespacesAndNewlines) }

    var body: some View {
        NavigationStack {
            Form {
                if let image {
                    Section {
                        NavigationLink {
                            ZoomedPhoto(image:image) {}.ignoresSafeArea(edges:.bottom)
                                .navigationTitle("Screenshot").navigationBarTitleDisplayMode(.inline)
                        } label: {
                            Image(uiImage:image).resizable().scaledToFit().frame(maxWidth:.infinity).frame(height:260)
                                .accessibilityLabel(hidden ? "Screenshot with messages and names hidden" : "Screenshot")
                        }
                        if own == nil { Button("Use a screenshot instead") { picking = true } }
                        else { Button("Use the picture of this screen") { own = nil } }
                    } footer: {
                        if own != nil { Text("Names can’t be hidden in your own screenshot. We can read everything in it.") }
                    }
                }
                Section {
                    TextField("What went wrong, or what would you like?",text:$text,axis:.vertical).lineLimit(3...8)
                        .onChange(of:text) { _,next in
                            if next.unicodeScalars.count > 8000 { text = String(next.unicodeScalars.prefix(8000)) }
                        }
                } footer: { Text("The people who make SZ Chat get this with your iPhone model, language, iOS and SZ Chat versions, and the name of this screen.") }
                Section {
                    Toggle("Include screenshot",isOn:$picture)
                    if picture && own == nil { Toggle("Hide messages and names",isOn:$hide) }
                }
                Section {
                    Toggle("You can answer me",isOn:$contact)
                } footer: { if contact { Text("Your name and Friends ID are sent too.") } }
            }
            .disabled(sending)
            .photosPicker(isPresented:$picking,selection:$picked,matching:.images,preferredItemEncoding:.current)
            .task(id:picked) {
                guard let picked else { return }
                let file = try? await picked.loadTransferable(type:ImportedMedia.self)
                let made = await Task.detached(priority:.userInitiated) {
                    file.flatMap { SmallPicture.whole($0.pending.url) }
                }.value
                guard !Task.isCancelled else { return }
                self.picked = nil
                if let made { own = made } else { unreadable = true }
            }
            .alert("This photo couldn’t be opened. Try another one.",isPresented:$unreadable) { Button("OK") {} }
            .alert("Couldn’t send your feedback",isPresented:$failed) { Button("OK") {} } message: { Text("Try again.") }
            .navigationTitle("Send feedback").navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement:.cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement:.confirmationAction) {
                    Button("Send",action:send).disabled(sending || (words.isEmpty && image == nil))
                }
            }
            .overlay {
                if sent {
                    ContentUnavailableView("Thank you",systemImage:"checkmark.circle")
                        .background(Color(uiColor:.systemBackground))
                }
            }
        }
        .overlay { if feedback.covered { Color(uiColor:.systemBackground).ignoresSafeArea() } }
        .interactiveDismissDisabled(!words.isEmpty || own != nil)
    }

    private func send() {
        sending = true
        var fields: JSON = ["text":words, "screen":draft.screen.isEmpty ? "Other" : draft.screen,
                            "language":Locale.preferredLanguages.first ?? "en", "hidden":image != nil && hidden, "contact":contact,
                            "build":Bundle.main.object(forInfoDictionaryKey:"CFBundleVersion") as? String ?? "",
                            "system":"\(UIDevice.current.systemName) \(UIDevice.current.systemVersion)", "device":Feedback.device]
        var file: URL?
        if let image {
            file = Feedback.save(image)
            guard let file else { failure(); return }
            fields["image_path"] = file.path
        }
        core.call("feedback_send",fields,showResultMessage:false,failure:{ _ in
            if let file { try? FileManager.default.removeItem(at:file) }
            failure()
        }) { _ in
            withAnimation { sent = true }
            DispatchQueue.main.asyncAfter(deadline:.now() + 1.2) { dismiss() }
        }
    }

    private func failure() {
        sending = false
        failed = true
    }
}

struct FeedbackSettings: View {
    @AppStorage("feedbackButton") private var enabled = true
    var body: some View {
        Section {
            Toggle(isOn:$enabled) { Label("Feedback button",systemImage:"exclamationmark.bubble").shown() }.findable("Feedback button")
            Button { Feedback.shared.take() } label: { Label("Send feedback",systemImage:"paperplane").shown() }.findable("Send feedback")
            NavigationLink { CallLogPage() } label: { Label("Call log",systemImage:"phone.badge.waveform").shown() }.findable("Call log")
        }
    }
}
