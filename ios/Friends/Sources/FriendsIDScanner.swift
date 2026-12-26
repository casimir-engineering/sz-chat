import AVFoundation
import CoreImage.CIFilterBuiltins
import ImageIO
import PhotosUI
import SwiftUI
import Vision
import VisionKit

struct FriendsIDScanControls: View {
    @Binding var id: String
    /// Opens the chat with somebody who is a friend already. Without it a code is only read.
    var open: ((String) -> Void)?
    @State private var camera = false
    @State private var photo: PhotosPickerItem?
    @State private var status = ""
    @State private var reading = false
    @Environment(\.scenePhase) private var phase

    var body: some View {
        Button { camera = true } label: { Label("Scan Friends ID", systemImage: "qrcode.viewfinder").shown() }
        PhotosPicker(selection: $photo, matching: .images) {
            Label("Import image", systemImage: "photo.on.rectangle").shown()
        }
        .disabled(reading)
            .coveredSheet(isPresented: $camera) {
                FriendsCameraSheet(open:open.map { open in { camera = false; open($0) } }) { candidate in
                    id = candidate
                    status = "Check the scanned Friends ID."
                    camera = false
                }
            }
            .onChange(of: phase) { _, value in
                if value == .background { camera = false }
            }
            .task(id: photo) {
                guard let item = photo else { return }
                reading = true
                defer {
                    if photo == item {
                        photo = nil
                        reading = false
                    }
                }
                guard let data = try? await item.loadTransferable(type: Data.self),
                      data.count <= 40 * 1024 * 1024 else {
                    if !Task.isCancelled { status = "Couldn’t open that image." }
                    return
                }
                let candidate = await Task.detached(priority: .userInitiated) { ScanReading(image: data)?.friendsID }.value
                guard !Task.isCancelled, photo == item else { return }
                if let candidate {
                    id = candidate
                    status = "Check the scanned Friends ID."
                } else {
                    status = "No single Friends ID found. Choose an image with a Friends ID or QR code."
                }
            }
        if reading { ProgressView("Reading image") }
        if !status.isEmpty { Text(status).font(.footnote).foregroundStyle(.secondary) }
    }
}

struct ScanReading: Equatable {
    var codes: [String] = []
    /// What stands in each code besides its text.
    var raw: [String: Data] = [:]
    var text: [String] = []
    var friendsID: String? { FriendsID.bundled.scanned(codes: codes, text: text) }
}

extension ScanReading {
    init(codes: [VNBarcodeObservation], text: [String]) {
        self.init(codes:codes.map { $0.payloadStringValue ?? "" },text:text)
        for code in codes {
            guard let text = code.payloadStringValue else { continue }
            raw[text] = (code.barcodeDescriptor as? CIQRCodeDescriptor)?.errorCorrectedPayload
        }
    }

    init?(image data: Data) {
        guard let source = CGImageSourceCreateWithData(data as CFData, nil),
              let image = CGImageSourceCreateThumbnailAtIndex(source, 0, [
                kCGImageSourceCreateThumbnailFromImageAlways: true,
                kCGImageSourceCreateThumbnailWithTransform: true,
                kCGImageSourceThumbnailMaxPixelSize: 2048
              ] as CFDictionary) else { return nil }
        let qr = VNDetectBarcodesRequest()
        qr.symbologies = [.qr]
        let text = VNRecognizeTextRequest()
        text.recognitionLevel = .accurate
        text.usesLanguageCorrection = false
        #if targetEnvironment(simulator)
        qr.revision = VNDetectBarcodesRequestRevision1 // The newer ones do not run in the simulator.
        #endif
        let handler = VNImageRequestHandler(cgImage: image)
        do {
            try handler.perform([qr])
            if qr.results?.isEmpty != false { try handler.perform([text]) }
        } catch { return nil }
        self.init(codes: qr.results ?? [],
                  text: (text.results ?? []).compactMap { $0.topCandidates(1).first?.string })
    }
}

private struct FriendsCameraSheet: View {
    let open: ((String) -> Void)?
    let use: (String) -> Void
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss
    @State private var asking = false
    @State private var check: ContactCheck?
    @State private var reading = ScanReading()
    @State private var unavailable = false

    var body: some View {
        let candidate = reading.friendsID
        NavigationStack {
            Group {
                if let check {
                    ContactCheckPage(check:check) {
                        if let open, ["checked","unavailable"].contains(check.result) {
                            Button(words:"Open chat") { open(check.chat) }.buttonStyle(.borderedProminent)
                        }
                        if !["checked","wrong"].contains(check.result) { Button(words:"Scan again") { reading = ScanReading(); self.check = nil } }
                    }
                } else if !unavailable && DataScannerViewController.isSupported {
                    CameraRecognition(reading: $reading, unavailable: $unavailable)
                        .safeAreaInset(edge: .bottom) {
                            VStack(spacing: 12) {
                                Text(candidate ?? "Point the camera at a Friends ID or QR code.")
                                    .multilineTextAlignment(.center)
                                if let candidate {
                                    Button(words:"Use Friends ID") { take(candidate) }.buttonStyle(.borderedProminent).disabled(asking)
                                }
                            }
                            .padding().frame(maxWidth: .infinity).background(.regularMaterial)
                        }
                } else {
                    ContentUnavailableView("Camera scanner unavailable", systemImage: "camera",
                                           description: Text("You can import an image or enter the Friends ID.")).shown()
                }
            }
            .screen("Scan Friends ID")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button(words:"Done") { dismiss() } } }
        }
    }

    private func take(_ candidate: String) {
        guard let open, core.compares, core.ready, let text = reading.codes.first else { use(candidate); return }
        asking = true
        ContactCheck.ask(text,raw:reading.raw[text],camera:true,core:core) { answer in
            asking = false
            if let answer, answer.result == "friend" { open(answer.chat) }
            else if let answer, answer.result != "new" { check = answer } else { use(answer?.friendsID.nonempty ?? candidate) }
        }
    }
}

struct CameraRecognition: UIViewControllerRepresentable {
    @Binding var reading: ScanReading
    @Binding var unavailable: Bool

    func makeUIViewController(context: Context) -> ScannerController {
        ScannerController(update: { reading = $0 }, failure: { unavailable = true })
    }

    func updateUIViewController(_ controller: ScannerController, context: Context) {}

    final class ScannerController: UIViewController {
        private let scanner = DataScannerViewController(
            recognizedDataTypes: [.text(), .barcode(symbologies: [.qr])],
            qualityLevel: .balanced, recognizesMultipleItems: true, isHighlightingEnabled: true)
        private let update: (ScanReading) -> Void
        private let failure: () -> Void
        private var reading: Task<Void, Never>?

        init(update: @escaping (ScanReading) -> Void, failure: @escaping () -> Void) {
            self.update = update
            self.failure = failure
            super.init(nibName: nil, bundle: nil)
        }

        required init?(coder: NSCoder) { nil }

        override func viewDidLoad() {
            super.viewDidLoad()
            addChild(scanner)
            let preview = scanner.view!
            preview.translatesAutoresizingMaskIntoConstraints = false
            view.addSubview(preview)
            NSLayoutConstraint.activate([
                preview.leadingAnchor.constraint(equalTo: view.leadingAnchor),
                preview.trailingAnchor.constraint(equalTo: view.trailingAnchor),
                preview.topAnchor.constraint(equalTo: view.topAnchor),
                preview.bottomAnchor.constraint(equalTo: view.bottomAnchor),
            ])
            scanner.didMove(toParent: self)
        }

        override func viewDidAppear(_ animated: Bool) {
            super.viewDidAppear(animated)
            reading?.cancel()
            reading = Task { [weak self] in
                guard let scanner = self?.scanner else { return }
                if AVCaptureDevice.authorizationStatus(for: .video) == .notDetermined {
                    guard await AVCaptureDevice.requestAccess(for: .video) else { self?.failure(); return }
                }
                guard !Task.isCancelled else { return }
                guard DataScannerViewController.isAvailable else { self?.failure(); return }
                do { try scanner.startScanning() }
                catch { self?.failure(); return }
                for await items in scanner.recognizedItems {
                    guard !Task.isCancelled else { break }
                    var codes: [VNBarcodeObservation] = []
                    var text: [String] = []
                    for item in items {
                        switch item {
                        case let .barcode(code): codes.append(code.observation)
                        case let .text(value): text.append(value.transcript)
                        @unknown default: break
                        }
                    }
                    self?.update(ScanReading(codes: codes, text: text))
                }
            }
        }

        override func viewWillDisappear(_ animated: Bool) {
            super.viewWillDisappear(animated)
            reading?.cancel()
            scanner.stopScanning()
        }
    }
}

/// Friends can’t add this person by an ID that hasn’t been given yet.
struct FriendsIDNote: View {
    @EnvironmentObject private var core: Friends

    var body: some View {
        let id = core.profile.object("id")
        if ["waiting","setting_up"].contains(id.text("state")) { Text(id.text("note")).shown() }
    }
}

struct MyFriendsQR: View {
    @EnvironmentObject var core: Friends
    @State private var copied = false
    /// The code itself comes from the library, another one each time: friends can check with it that it is really this person.
    @StateObject private var live = LiveView()
    private var id: String { core.ownID }

    var body: some View {
        let name = core.profile.object("name").text("value"), state = core.profile.object("id").text("state")
        ScrollView {
            VStack(spacing: 20) {
                if !id.isEmpty, let code = qrImage(id) {
                    VStack(spacing: 12) {
                        Group {
                            if core.compares {
                                // White until it is there.
                                Color.white.aspectRatio(1,contentMode:.fit).overlay {
                                    if let own = ownCode(live.data) { Image(uiImage: own).interpolation(.none).resizable().accessibilityHidden(true) }
                                    else if live.failed {
                                        VStack(spacing:12) {
                                            Words("Couldn’t show your code.").foregroundStyle(.black).multilineTextAlignment(.center)
                                            Button(words:"Try again") { live.open("my_code",[:],core:core) }.buttonStyle(.bordered)
                                        }.padding(28)
                                    }
                                }
                                .frame(maxWidth: 280)
                            } else {
                                Image(uiImage: code).interpolation(.none).resizable().scaledToFit().frame(maxWidth: 220).padding(EdgeInsets(top:28,leading:28,bottom:0,trailing:28)).accessibilityHidden(true)
                            }
                        }
                        Text(verbatim: "@" + id).font(.headline.monospaced()).foregroundStyle(.black)
                            .multilineTextAlignment(.center).padding(.horizontal,28)
                    }
                    .padding(.bottom,28)
                    .background(.white)
                    .clipShape(RoundedRectangle(cornerRadius: 22))
                    if state == "waiting" {
                        FriendsIDNote().font(.footnote).foregroundStyle(.secondary).multilineTextAlignment(.center)
                    } else {
                        Group {
                            if core.compares { Words("Friends scan this in SZ Chat to add you, or to check that it’s really you.") }
                            else { Words("Your friend scans this in SZ Chat to send you a friend request.") }
                        }.font(.footnote).foregroundStyle(.secondary).multilineTextAlignment(.center)
                        HStack(spacing:12) {
                            Button {
                                MessageClipboard.copy(id)
                                copied = true
                            } label: { Label(copied ? "Copied" : "Copy Friends ID",systemImage:copied ? "checkmark" : "doc.on.doc").shown() }
                            if let picture = qrPicture(code) {
                                ShareLink(item:picture,message:Text(verbatim:"To add me in SZ Chat, scan this code or enter @\(id)."),
                                          preview:SharePreview("My QR code in SZ Chat",image:picture)) { Label("Share",systemImage:"square.and.arrow.up").shown() }
                            }
                        }.buttonStyle(.bordered).buttonBorderShape(.capsule)
                    }
                } else if state == "setting_up" {
                    FriendsIDNote().foregroundStyle(.secondary).multilineTextAlignment(.center).padding(.top,40)
                } else {
                    Words("Your QR code isn’t ready yet. Connect to the internet and it appears here.").foregroundStyle(.secondary)
                        .multilineTextAlignment(.center).padding(.top,40)
                }
            }.padding(24).frame(maxWidth: .infinity)
        }
        .screen("My QR code",title:name)
        .navigationBarTitleDisplayMode(.inline)
        .scanButton()
        .follows(live,"my_code",when:core.compares)
        .asksAboutScan(live.data.object("question"),here:true)
    }

    /// The library’s squares, with a white edge of four on each side.
    private func ownCode(_ data: JSON) -> UIImage? {
        guard let size = data["size"] as? Int, (21...177).contains(size), let bits = Data(base64Encoded:data.text("squares")),
              bits.count * 8 >= size * size else { return nil }
        let edge = 4, side = size + 2 * edge
        let format = UIGraphicsImageRendererFormat()
        format.scale = 1
        format.opaque = true
        return UIGraphicsImageRenderer(size:CGSize(width:side,height:side),format:format).image { page in
            UIColor.white.setFill()
            page.fill(CGRect(x:0,y:0,width:side,height:side))
            UIColor.black.setFill()
            for at in 0..<size * size where bits[at / 8] & (0x80 >> (at % 8)) != 0 {
                page.fill(CGRect(x:at % size + edge,y:at / size + edge,width:1,height:1))
            }
        }
    }

    /// With white around it: other apps can show it on black.
    private func qrPicture(_ code: UIImage) -> Image? {
        let edge = code.size.width / 8, side = code.size.width + 2 * edge
        let format = UIGraphicsImageRendererFormat()
        format.scale = 2
        return Image(uiImage:UIGraphicsImageRenderer(size:CGSize(width:side,height:side),format:format).image { page in
            UIColor.white.setFill()
            page.fill(CGRect(x:0,y:0,width:side,height:side))
            page.cgContext.interpolationQuality = .none
            code.draw(in:CGRect(x:edge,y:edge,width:code.size.width,height:code.size.width))
        })
    }
}

private func qrImage(_ id: String) -> UIImage? {
    let filter = CIFilter.qrCodeGenerator()
    filter.message = Data(id.utf8)
    guard let output = filter.outputImage?.transformed(by: CGAffineTransform(scaleX: 8, y: 8)),
          let bitmap = CIContext().createCGImage(output, from: output.extent) else { return nil }
    return UIImage(cgImage: bitmap)
}
