import AVFoundation
import CoreImage.CIFilterBuiltins
import ImageIO
import PhotosUI
import SwiftUI
import Vision
import VisionKit

struct FriendsIDScanControls: View {
    @Binding var id: String
    @State private var camera = false
    @State private var photo: PhotosPickerItem?
    @State private var status = ""
    @State private var reading = false
    @Environment(\.scenePhase) private var phase

    var body: some View {
        Button { camera = true } label: { Label("Scan Friends ID", systemImage: "qrcode.viewfinder") }
        PhotosPicker(selection: $photo, matching: .images) {
            Label("Import image", systemImage: "photo.on.rectangle")
        }
        .disabled(reading)
            .sheet(isPresented: $camera) {
                FriendsCameraSheet { candidate in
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
                let candidate = await Task.detached(priority: .userInitiated) { scanImage(data) }.value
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

private func scanImage(_ data: Data) -> String? {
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
    do { try VNImageRequestHandler(cgImage: image).perform([qr, text]) }
    catch { return nil }
    return FriendsID.bundled.scanned(codes: (qr.results ?? []).map { $0.payloadStringValue ?? "" },
                                   text: (text.results ?? []).compactMap { $0.topCandidates(1).first?.string })
}

private struct FriendsCameraSheet: View {
    let use: (String) -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var candidate: String?
    @State private var unavailable = false

    var body: some View {
        NavigationStack {
            Group {
                if !unavailable && DataScannerViewController.isSupported {
                    CameraRecognition(candidate: $candidate, unavailable: $unavailable)
                        .safeAreaInset(edge: .bottom) {
                            VStack(spacing: 12) {
                                Text(candidate ?? "Point the camera at a Friends ID or QR code.")
                                    .multilineTextAlignment(.center)
                                if let candidate {
                                    Button("Use Friends ID") { use(candidate) }.buttonStyle(.borderedProminent)
                                }
                            }
                            .padding().frame(maxWidth: .infinity).background(.regularMaterial)
                        }
                } else {
                    ContentUnavailableView("Camera scanner unavailable", systemImage: "camera",
                                           description: Text("You can import an image or enter the Friends ID."))
                }
            }
            .navigationTitle("Scan Friends ID")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Done") { dismiss() } } }
        }
    }
}

private struct CameraRecognition: UIViewControllerRepresentable {
    @Binding var candidate: String?
    @Binding var unavailable: Bool

    func makeUIViewController(context: Context) -> ScannerController {
        ScannerController(update: { candidate = $0 }, failure: { unavailable = true })
    }

    func updateUIViewController(_ controller: ScannerController, context: Context) {}

    final class ScannerController: UIViewController {
        private let scanner = DataScannerViewController(
            recognizedDataTypes: [.text(), .barcode(symbologies: [.qr])],
            qualityLevel: .balanced, recognizesMultipleItems: true, isHighlightingEnabled: true)
        private let update: (String?) -> Void
        private let failure: () -> Void
        private var reading: Task<Void, Never>?

        init(update: @escaping (String?) -> Void, failure: @escaping () -> Void) {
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
                    var codes: [String] = []
                    var text: [String] = []
                    for item in items {
                        switch item {
                        case let .barcode(code): codes.append(code.payloadStringValue ?? "")
                        case let .text(value): text.append(value.transcript)
                        @unknown default: break
                        }
                    }
                    self?.update(FriendsID.bundled.scanned(codes: codes, text: text))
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

struct MyFriendsQR: View {
    @EnvironmentObject var core: Friends
    private var id: String { core.profile.object("id").text("friends_id") }

    var body: some View {
        ScrollView {
            VStack(spacing: 20) {
                if !id.isEmpty, let code = qrImage(id) {
                    VStack(spacing: 12) {
                        Image(uiImage: code).interpolation(.none).resizable().scaledToFit()
                            .frame(maxWidth: 220).accessibilityHidden(true)
                        Text(verbatim: id).font(.headline.monospaced()).foregroundStyle(.black)
                            .multilineTextAlignment(.center)
                    }
                    .padding(28)
                    .background(.white, in: RoundedRectangle(cornerRadius: 22))
                    Text("Ask your friend to scan this code in SZ Chat.").font(.footnote).foregroundStyle(.secondary)
                } else {
                    ContentUnavailableView("Friends ID unavailable", systemImage: "qrcode")
                }
            }.padding(24).frame(maxWidth: .infinity)
        }
        .navigationTitle("My QR code")
        .navigationBarTitleDisplayMode(.inline)
    }
}

private func qrImage(_ id: String) -> UIImage? {
    let filter = CIFilter.qrCodeGenerator()
    filter.message = Data(id.utf8)
    guard let output = filter.outputImage?.transformed(by: CGAffineTransform(scaleX: 8, y: 8)),
          let bitmap = CIContext().createCGImage(output, from: output.extent) else { return nil }
    return UIImage(cgImage: bitmap)
}
