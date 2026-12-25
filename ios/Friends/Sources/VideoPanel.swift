import SwiftUI
import AVFoundation

/// During app sharing, only the persistent control bar intercepts touches. The underlying
/// app remains interactive, including navigation, while screen sharing is active.
final class CallWindow: CoverWindow {
    var sharing = false {
        didSet {
            guard sharing != oldValue else { return }
            covers = !sharing
            if sharing { giveKey() } else { takeKey() }
        }
    }
    override func point(inside point: CGPoint, with event: UIEvent?) -> Bool {
        guard sharing else { return super.point(inside:point, with:event) }
        let bar = CGRect(x:bounds.midX - 165, y:safeAreaInsets.top + 54, width:330, height:64)
        return bar.contains(point)
    }
}

private final class PreviewSurface: UIView {
    override class var layerClass: AnyClass { AVCaptureVideoPreviewLayer.self }
}

struct LocalCamera: UIViewRepresentable {
    let session: AVCaptureSession

    func makeUIView(context: Context) -> UIView {
        let surface = PreviewSurface()
        (surface.layer as? AVCaptureVideoPreviewLayer)?.videoGravity = .resizeAspectFill
        return surface
    }

    func updateUIView(_ view: UIView, context: Context) {
        (view.layer as? AVCaptureVideoPreviewLayer)?.session = session
    }
}

struct VideoStage: View {
    @ObservedObject var video: CallVideo
    var clean = false

    var body: some View {
        ZStack {
            Color.black
            if video.viewing && video.gallery.supported {
                GalleryStage(video:video,player:video.player,clean:clean)
            } else if video.viewing {
                if let picture = video.picture {
                    Image(decorative:picture, scale:1).resizable().scaledToFit()
                        .accessibilityLabel(video.remote == .screen ? "Shared screen" : "Incoming camera")
                } else {
                    Label("Waiting for video…", systemImage:"video").shown().foregroundStyle(.white)
                }
            }
            if let camera = video.camera, !video.viewing || (!clean && !video.gallery.supported) {
                if video.viewing {
                    LocalCamera(session:camera).frame(width:96,height:140)
                        .clipShape(RoundedRectangle(cornerRadius:14))
                        .padding(8).frame(maxWidth:.infinity,maxHeight:.infinity,alignment:.bottomTrailing)
                } else { LocalCamera(session:camera) }
            }
        }
        .clipShape(RoundedRectangle(cornerRadius:clean ? 0 : 18))
        .overlay(alignment:.topTrailing) {
            if !clean && video.viewing && !video.gallery.supported {
                Button { video.hide() } label: {
                    Label("Hide video", systemImage:"eye.slash").shown().padding(9).background(.black.opacity(0.7), in:Capsule())
                }
                .font(.caption.bold()).padding(8)
            }
        }
    }
}

struct VideoControls: View {
    @ObservedObject var video: CallVideo
    let name: String
    let canPublish: Bool
    let conference: Bool
    @AppStorage("screenTextPriority") private var textPriority = true
    @State private var confirmScreen = false
    @State private var picking = false
    @State private var confirmCamera = false

    var body: some View {
        VStack(spacing:10) {
            if video.canViewGroup && !video.viewing {
                VStack(spacing:4) {
                    Button { video.viewGroup() } label: {
                        Label("View group video",systemImage:"square.grid.2x2.fill").shown()
                    }
                    .buttonStyle(.borderedProminent)
                    .disabled(video.asking)
                    Text("Includes new cameras and shared screens in this call.").shown()
                        .font(.caption).foregroundStyle(.white.opacity(0.85))
                }
            }
            if !video.gallery.supported && video.selection.multiple && !video.selection.choices.isEmpty {
                Menu {
                    Button { video.focus("") } label: {
                        Label("Automatic",systemImage:video.selection.focus.isEmpty ? "checkmark" : "arrow.triangle.2.circlepath").shown()
                    }
                    if PickSearch.needed(video.selection.choices.count) {
                        Button { picking = true } label: { Label("Choose video…",systemImage:video.selection.focus.isEmpty ? "person.2" : "checkmark").shown() }
                    } else { ForEach(video.selection.choices) { item in
                        Button { video.focus(item.id) } label: {
                            Label(item.label,systemImage:video.selection.focus == item.id
                                  ? "checkmark" : item.kind == .screen ? "rectangle.on.rectangle" : "video.fill")
                        }
                    } }
                } label: {
                    HStack(spacing:6) {
                        Image(systemName:"person.2.fill").shown()
                        Text(verbatim:video.selection.current?.label ?? "Choose video").lineLimit(1)
                        Image(systemName:"chevron.up.chevron.down").shown().font(.caption)
                    }
                }
                .accessibilityHint("Choose whose video to view")
                .coveredSheet(isPresented:$picking) {
                    VideoPicker(sources:video.selection.choices,chosen:video.selection.focus) { video.focus($0.id) }
                }
            }
            if let source = video.selection.current, !video.gallery.supported && video.receivesVideo && !video.viewing {
                Button { video.view(source) } label: {
                    Label(source.kind == .screen ? "View shared screen" : "View camera",
                          systemImage:source.kind == .screen ? "rectangle.on.rectangle" : "video.fill").shown()
                }
                .accessibilityHint(Text(verbatim:source.label))
                .buttonStyle(.borderedProminent)
                .disabled(video.asking)
            }
            if video.paused && video.local == .camera {
                Label("Video paused · Voice continues",systemImage:"wifi.exclamationmark").shown()
                    .font(.footnote).accessibilityAddTraits(.updatesFrequently)
            }
            if let problem = video.problem { Text(problem).font(.footnote).multilineTextAlignment(.center) }
            if canPublish {
                HStack(spacing:12) {
                    if video.local == .camera {
                        Button { video.stop() } label: { Label("Stop video", systemImage:"video.slash.fill").shown() }.tint(.red)
                        Button { video.flip() } label: { Label("Flip", systemImage:"camera.rotate.fill").shown() }
                    } else {
                        Button { confirmCamera = true } label: { Label("Camera", systemImage:"video.fill").shown() }
                        Button { confirmScreen = true } label: { Label("Share screen", systemImage:"rectangle.on.rectangle").shown() }
                    }
                }
                .font(.subheadline.weight(.medium))
                .buttonStyle(.bordered)
                .tint(.white)
                .disabled(video.asking || (!video.canShare && video.local == .off))
            }
        }
        .alert("Share camera with " + name + "?", isPresented:$confirmCamera) {
            Button("Start video") { video.startCamera() }
            Button("Cancel", role:.cancel) {}
        } message: {
            if conference { Text("Everyone in this call can view your camera, including people who join later.") }
            else { Text("Your front camera will turn on. You can flip cameras or stop video during the call.") }
        }
        .alert("Share screen with " + name + "?", isPresented:$confirmScreen) {
            Button("Share SZ Chat") { video.startScreen(textPriority:textPriority) }
            if BroadcastHost.available {
                Button("Share entire screen…") { video.prepareBroadcast(textPriority:textPriority) }
            }
            Button("Cancel", role:.cancel) {}
        } message: {
            if conference { Text("Everyone in this call, including later arrivals, can see what you share. Choose Share SZ Chat to keep other apps private.") }
            else { Text("Share SZ Chat shows only the chats and files you open here. App audio stays private.") }
        }
        .sheet(isPresented:Binding(get:{ video.pickingBroadcast },set:{ if !$0 { video.cancelPicker() } })) {
            BroadcastPicker(name:name,conference:conference,cancel:video.cancelPicker)
        }
    }
}

struct ScreenBar: View {
    @ObservedObject var phone: DirectCalls
    @ObservedObject var video: CallVideo
    @AppStorage("screenTextPriority") private var textPriority = true

    var body: some View {
        HStack(spacing:6) {
            Button { phone.video.stop() } label: {
                VStack(spacing:1) {
                    Label(video.entireScreen ? "Stop broadcast" : "Stop sharing", systemImage:"stop.circle.fill").shown().font(.subheadline.bold())
                    if video.paused { Text("Sharing paused").shown().font(.caption2) }
                }
            }
            .lineLimit(1).minimumScaleFactor(0.75)
            Toggle(isOn:$textPriority) {
                Text("Text priority").shown().font(.caption.bold()).lineLimit(1).minimumScaleFactor(0.75)
                    .padding(.horizontal,7).frame(height:34)
                    .foregroundStyle(textPriority ? Color(uiColor:UIColor(rgb:0x941327)) : .white)
                    .background(textPriority ? Color.white : Color.white.opacity(0.14), in:Capsule())
                    .frame(height:44)
            }
            .toggleStyle(.button).buttonStyle(.plain)
            .accessibilityHint("Keep text clearer when bandwidth is low")
            .onChange(of:textPriority) { _, enabled in video.setTextPriority(enabled) }
            Button { phone.mute() } label: {
                Image(systemName:phone.muted ? "mic.slash.fill" : "mic.fill").shown().frame(width:36,height:40)
            }.accessibilityLabel(phone.muted ? "Unmute" : "Mute")
            Button { phone.hangUp() } label: {
                Image(systemName:"phone.down.fill").shown().frame(width:36,height:40)
            }.accessibilityLabel(phone.current.conference ? "Leave call" : "End call")
        }
        .foregroundStyle(.white)
        .padding(.horizontal,12).frame(maxWidth:330).frame(height:48)
        .background(Color(uiColor:UIColor(rgb:0xaf172e)),in:Capsule())
        .padding(.top,60)
        .frame(maxWidth:.infinity,maxHeight:.infinity,alignment:.top)
    }
}
