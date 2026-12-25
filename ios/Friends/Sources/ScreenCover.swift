import AVFoundation
import SwiftUI
import UIKit

/// SZ Chat's own words. A screenshot with hidden messages shows these; any other text on a screen is covered,
/// also when nobody thought of it.
struct Words: View {
    private let text: String
    init(_ text: StaticString) { self.text = ScreenCover.own(text) }
    var body: some View { Text(verbatim:text).shown() }
}

extension Button where Label == Words {
    init(words: StaticString, role: ButtonRole? = nil, action: @escaping () -> Void) {
        self.init(role:role,action:action) { Words(words) }
    }
}

extension NavigationLink where Label == Words {
    init(words: StaticString, @ViewBuilder destination: () -> Destination) {
        self.init(destination:destination) { Words(words) }
    }
}

extension Section where Parent == Words, Content: View, Footer == EmptyView {
    init(words: StaticString, @ViewBuilder content: () -> Content) {
        self.init(content:content) { Words(words) }
    }
}

extension Toggle where Label == Words {
    init(words: StaticString, isOn: Binding<Bool>) { self.init(isOn:isOn) { Words(words) } }
}

extension ScreenCover {
    /// Waits until no sheet is on screen or closing.
    @MainActor static func settled() async {
        for _ in 0..<60 {
            let windows = UIApplication.shared.connectedScenes.compactMap { ($0 as? UIWindowScene)?.keyWindow }
            guard windows.contains(where:{ $0.rootViewController?.presentedViewController != nil }) else { return }
            try? await Task.sleep(for:.milliseconds(50))
        }
    }
}

extension View {
    /// Stays visible in a screenshot with hidden messages. Only for what says nothing about a person or a chat.
    func shown() -> some View { unredacted() }

    /// For a label from the library: visible if it is one of its fixed ones, as others can hold a name.
    func shown(ifFixed label: String) -> some View {
        transformEnvironment(\.redactionReasons) { if ScreenCover.fixed.contains(label) { $0 = [] } }
    }

    /// Sheets do not take the covering from the screen below. One opened with `sheet` is covered as a whole.
    func coveredSheet<Content: View>(isPresented: Binding<Bool>, onDismiss: (() -> Void)? = nil,
                                     @ViewBuilder content: @escaping () -> Content) -> some View {
        sheet(isPresented:isPresented,onDismiss:onDismiss) { content().modifier(FeedbackCover()) }
    }

    func coveredFull<Content: View>(isPresented: Binding<Bool>, @ViewBuilder content: @escaping () -> Content) -> some View {
        fullScreenCover(isPresented:isPresented) { content().modifier(FeedbackCover()) }
    }

    func coveredSheet<Item: Identifiable, Content: View>(item: Binding<Item?>, onDismiss: (() -> Void)? = nil,
                                                         @ViewBuilder content: @escaping (Item) -> Content) -> some View {
        sheet(item:item,onDismiss:onDismiss) { content($0).modifier(FeedbackCover()) }
    }

    /// The title and the name feedback gives this screen. A screen without it is covered as a whole.
    func screen(_ name: StaticString) -> some View {
        screenMark(name).navigationTitle(ScreenCover.own(name))
    }

    /// For a title that can hold a name.
    func screen(_ name: StaticString, title: String) -> some View {
        screenMark(name).navigationTitle(title)
    }

    /// For a screen whose bar shows something else than a title. Each screen takes the covering itself:
    /// a navigation stack in a sheet does not pass it on. The marker inside tells whether it arrived.
    func screenMark(_ name: StaticString) -> some View {
        background(ScreenMarker(name:"\(name)")).modifier(FeedbackCover())
    }
}

private final class ScreenMark: UIView {
    var name = ""
    var covered = false
}

private struct ScreenMarker: UIViewRepresentable {
    let name: String
    func makeUIView(context: Context) -> ScreenMark {
        let view = ScreenMark()
        view.isUserInteractionEnabled = false
        view.isAccessibilityElement = false
        return view
    }
    func updateUIView(_ view: ScreenMark, context: Context) {
        view.name = name
        view.covered = context.environment.redactionReasons.contains(.placeholder)
    }
}

/// Finds what SwiftUI did not cover itself: fields, bars, dialogs, photos, players and the camera.
enum ScreenCover {
    /// Fields and dialogs name these themselves.
    private static var words: Set<String> = ["Search", "Message", "Cancel", "Done", "OK", "Edit", "Remove", "Delete",
        "Delete folder", "Delete agent", "Apply and delete folders", "Call group", "Change picture", "Decline", "Revoke", "Save", "Start video",
        "Add friends", "Add to folder", "Assistant settings", "Chat access", "Chat folders", "Choose picture", "Choose video…", "Clear chat", "Contacts", "Copy", "Copy link", "Copy text", "Copy translation", "Edit folder",
        "Files", "Forward", "Info", "Manage agents", "Mark as done", "Mark as open", "Mark as read", "Mute", "New group", "Photo", "Photo or video", "Pin video", "Pin video…",
        "React", "Remove from chats", "Rename group", "Remove from folder", "Reply", "Save to Photos", "Select", "Select chats", "Search folders", "Share",
        "Translate", "Undo all assistant changes", "Unmute", "Mark as unread", "Pin", "Unpin", "Archive", "Unarchive", "Rename", "Move to folder", "New folder inside", "Discard draft", "Delete chat", "For 1 hour", "For 8 hours", "Always", "Use our server", "Translate all", "All messages", "From the next message on", "Use OpenRouter", "Use the app’s own picture"]

    static let fixed: Set<String> = [
        "Accept", "Accepted", "Cancel", "Cancelled", "Cancel request", "Decline", "Declined", "Delivered", "Download here",
        "Get again", "Get link", "Not delivered", "Open", "Received", "Retry", "Sending…", "Sent", "Try again", "Waiting…",
        "Nearby", "Nearby, on your network", "Nearby, over Bluetooth", "Online", "Online, direct",
        "Online, through the relay", "Not connected right now", "Not nearby right now", "Couldn’t connect just now",
        "Queued", "Failed", "Not sent", "Download",
    ]

    static func own(_ text: StaticString) -> String {
        let text = "\(text)"
        words.insert(text)
        return text
    }

    struct Reading {
        var screen = ""
        var covers = [CGRect]()
        /// False while a screen has not taken the covering.
        var ready = true
    }

    /// From the lowest to the highest.
    static func read(_ windows: [UIWindow]) -> Reading {
        var all = Reading()
        for window in windows {
            let next = read(window)
            // Only the bar shows of a call while the app is shared.
            if (window as? CallWindow)?.sharing != false, window !== windows.first {
                all.covers += next.covers
                all.ready = all.ready && next.ready
            } else {
                all.covers = next.covers
                all.ready = next.ready
            }
            if !next.screen.isEmpty { all.screen = next.screen }
        }
        return all
    }

    private static func read(_ window: UIWindow) -> Reading {
        var reading = Reading()
        var screens = [UIView]()
        var controller = window.rootViewController
        while let current = controller {
            guard let view = current.viewIfLoaded, view.window === window else { break }
            let dialog = current is UIAlertController
            let frame = visible(view,in:window)
            if !frame.isEmpty { screens.append(view) }
            if !dialog, current !== window.rootViewController {
                // Nothing to cover where the sheet lies over the screen below.
                reading.covers.removeAll { frame.contains($0) }
            }
            var marks = [ScreenMark]()
            var covers = [CGRect]()
            walk(view,in:window,marks:&marks,covers:&covers)
            if let name = marks.last?.name { reading.screen = name }
            let reviewed = !marks.isEmpty && marks.allSatisfy(\.covered)
            if !dialog, !reviewed { reading.ready = false }
            reading.covers += dialog || reviewed ? covers : frame.isEmpty ? [] : [frame]
            controller = current.presentedViewController
        }
        // An open menu lies in the window itself, beside the screens. It can offer folders and people by name.
        for layer in window.subviews where !screens.contains(where:{ $0.isDescendant(of:layer) }) {
            var marks = [ScreenMark]()
            walk(layer,in:window,marks:&marks,covers:&reading.covers)
        }
        return reading
    }

    private static func visible(_ view: UIView, in window: UIWindow) -> CGRect {
        view.convert(view.bounds,to:window).intersection(window.bounds)
    }

    private static func walk(_ view: UIView, in window: UIWindow, marks: inout [ScreenMark], covers: inout [CGRect]) {
        guard !view.isHidden, view.alpha > 0.01 else { return }
        if let mark = view as? ScreenMark { marks.append(mark); return }
        if personal(view) {
            let frame = visible(view,in:window)
            if frame.width > 0, frame.height > 0 { covers.append(frame) }
            return
        }
        for child in view.subviews { walk(child,in:window,marks:&marks,covers:&covers) }
    }

    private static func personal(_ view: UIView) -> Bool {
        if let field = view as? UITextField { return field.text?.isEmpty == false }
        if let field = view as? UITextView { return !field.text.isEmpty }
        if let label = view as? UILabel { return label.text.map { !$0.isEmpty && !words.contains($0) } ?? false }
        if let image = (view as? UIImageView)?.image { return !image.isSymbolImage && !system(view) }
        if view.layer is AVPlayerLayer || view.layer is AVCaptureVideoPreviewLayer { return true }
        return !system(view)
    }

    /// Parts of UIKit and SwiftUI draw no content of their own beyond the cases above.
    private static func system(_ view: UIView) -> Bool {
        let type = type(of:view)
        if type == UIImageView.self { return false }
        let path = Bundle(for:type).bundlePath
        return ["UIKit","SwiftUI","DesignLibrary"].contains { path.contains("/" + $0) }
    }
}
