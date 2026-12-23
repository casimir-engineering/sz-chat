import SwiftUI
import UniformTypeIdentifiers
import Vision
import CoreImage

/// Works only on the viewer's size-bounded ImageIO thumbnail. The thumbnail
/// already accounts for EXIF rotation and mirroring.
struct ScanResult {
    enum Code {
        case text(String)
        case binary(Data)
        case unreadable
    }
    let codes: [Code]
    let text: String
    let problems: [String]
    var empty: Bool { codes.isEmpty && text.isEmpty }

    static func read(_ image: CGImage, turns: Int) async -> ScanResult? {
        let qr = VNDetectBarcodesRequest()
        qr.symbologies = [.qr]
        let ocr = VNRecognizeTextRequest()
        ocr.recognitionLevel = .accurate
        ocr.automaticallyDetectsLanguage = true
        ocr.usesLanguageCorrection = false
        let orientation: CGImagePropertyOrientation = [.up, .right, .down, .left][turns % 4]
        let job = Task.detached(priority:.userInitiated) { () -> ScanResult? in
            let handler = VNImageRequestHandler(cgImage:image,orientation:orientation)
            var codes = [Code]()
            var problems = [String]()
            var codeBounds = [CGRect]()
            do {
                do { try handler.perform([qr]) }
                catch {
                    guard !Task.isCancelled, qr.revision != VNDetectBarcodesRequestRevision3 else { throw error }
                    qr.revision = VNDetectBarcodesRequestRevision3
                    qr.symbologies = [.qr]
                    try handler.perform([qr])
                }
                let matches = (qr.results ?? []).sorted { a, b in
                    a.boundingBox.midY == b.boundingBox.midY ? a.boundingBox.minX < b.boundingBox.minX :
                        a.boundingBox.midY > b.boundingBox.midY
                }
                for result in matches {
                    codeBounds.append(result.boundingBox)
                    if let value = result.payloadStringValue { codes.append(.text(value)) }
                    else if let data = result.payloadData { codes.append(.binary(data)) }
                    else { codes.append(.unreadable) }
                }
            } catch {
                guard !Task.isCancelled else { return nil }
                // The Vision barcode model may be unavailable, including on Simulator.
                // Use the same normalized, oriented coordinates as RecognizeText.
                if let detector = CIDetector(ofType:CIDetectorTypeQRCode,context:nil,
                                             options:[CIDetectorAccuracy:CIDetectorAccuracyHigh]) {
                    let photo = CIImage(cgImage:image).oriented(orientation)
                    let bounds = photo.extent
                    let scale = CGAffineTransform(scaleX:1/bounds.width,y:1/bounds.height)
                    for case let code as CIQRCodeFeature in detector.features(in:photo) {
                        codeBounds.append(code.bounds.offsetBy(dx:-bounds.minX,dy:-bounds.minY).applying(scale))
                        codes.append(code.messageString.map(Code.text) ?? .unreadable)
                    }
                } else { problems.append("Couldn’t scan QR codes.") }
            }
            guard !Task.isCancelled else { return nil }
            var lines = [String]()
            do {
                // High contrast QR patterns can make Vision infer the wrong script or
                // reading direction. Suppress them only in the transient OCR input.
                if codeBounds.isEmpty { try handler.perform([ocr]) }
                else {
                    var page = CIImage(cgImage:image).oriented(orientation)
                    let bounds = page.extent
                    for area in codeBounds {
                        let rect = area.applying(CGAffineTransform(scaleX:bounds.width,y:bounds.height))
                            .offsetBy(dx:bounds.minX,dy:bounds.minY).integral.intersection(bounds)
                        guard !rect.isEmpty else { continue }
                        page = CIImage(color:.white).cropped(to:rect).composited(over:page)
                    }
                    if let bitmap = CIContext(options:[.cacheIntermediates:false]).createCGImage(page,from:bounds) {
                        try VNImageRequestHandler(cgImage:bitmap).perform([ocr])
                    } else { try handler.perform([ocr]) }
                }
                lines = (ocr.results ?? []).compactMap { item in
                    // Printed QR finder patterns sometimes look like isolated characters.
                    let center = CGPoint(x:item.boundingBox.midX,y:item.boundingBox.midY)
                    guard !codeBounds.contains(where: { $0.contains(center) }) else { return nil }
                    return item.topCandidates(1).first?.string
                }
            } catch { problems.append("Couldn’t recognize text.") }
            return ScanResult(codes:codes,text:lines.joined(separator:"\n"),problems:problems)
        }
        return await withTaskCancellationHandler {
            await job.value
        } onCancel: {
            job.cancel()
            qr.cancel()
            ocr.cancel()
        }
    }
}

@MainActor private enum ScanClipboard {
    static func copy(_ value: ScanResult.Code) {
        let item: [String: Any]
        switch value {
        case .text(let string): item = [UTType.utf8PlainText.identifier:Data(string.utf8)]
        case .binary(let data): item = [UTType.data.identifier:data]
        case .unreadable: return
        }
        UIPasteboard.general.setItems([item],options:[.localOnly:true,.expirationDate:Date().addingTimeInterval(60)])
    }
}

/// A read-only selection surface. Keep native selection handles and keyboard
/// shortcuts, without URL activation, drag export, translation or sharing.
private final class ScanTextView: UITextView, UITextViewDelegate {
    var copied: (() -> Void)?

    override func canPerformAction(_ action: Selector, withSender sender: Any?) -> Bool {
        if action == #selector(copy(_:)) { return selectedRange.length > 0 }
        return (action == #selector(select(_:)) || action == #selector(selectAll(_:))) &&
            super.canPerformAction(action,withSender:sender)
    }

    override func copy(_ sender: Any?) {
        guard let selection = selectedTextRange, let value = text(in:selection), !value.isEmpty else { return }
        ScanClipboard.copy(.text(value))
        copied?()
    }

    func textView(_ textView: UITextView, editMenuForTextIn range: NSRange,
                  suggestedActions: [UIMenuElement]) -> UIMenu? {
        let all = UIAction(title:"Select All") { [weak self] _ in self?.selectAll(nil) }
        let copy = UIAction(title:"Copy") { [weak self] _ in self?.copy(nil) }
        return UIMenu(children:range.length > 0 ? [copy,all] : [all])
    }
}

private struct SelectableScanText: UIViewRepresentable {
    let value: String
    let copied: () -> Void

    func makeUIView(context: Context) -> ScanTextView {
        let view = ScanTextView()
        view.delegate = view
        view.isEditable = false
        view.isSelectable = true
        view.isScrollEnabled = false
        view.dataDetectorTypes = []
        view.textDragInteraction?.isEnabled = false
        view.backgroundColor = .clear
        view.font = .preferredFont(forTextStyle:.body)
        view.adjustsFontForContentSizeCategory = true
        view.textContainerInset = .zero
        view.textContainer.lineFragmentPadding = 0
        view.setContentCompressionResistancePriority(.defaultLow,for:.horizontal)
        if #available(iOS 18.0, *) { view.writingToolsBehavior = .none }
        return view
    }
    func updateUIView(_ view: ScanTextView, context: Context) {
        if view.text != value { view.text = value }
        view.copied = copied
    }
    func sizeThatFits(_ proposal: ProposedViewSize, uiView: ScanTextView, context: Context) -> CGSize? {
        guard let width = proposal.width else { return nil }
        return uiView.sizeThatFits(CGSize(width:width,height:.greatestFiniteMagnitude))
    }
}

struct ImageScan: View {
    let image: CGImage
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var phase
    @State private var result: ScanResult?
    @State private var attempts = 0
    @State private var turns = 0
    @State private var copied: UUID?

    var body: some View {
        NavigationStack {
            ZStack {
                if let result {
                    if result.empty {
                        ContentUnavailableView {
                            Label(result.problems.isEmpty ? "No text or QR codes" : "Couldn’t scan image",
                                  systemImage:"text.viewfinder")
                        } description: {
                            Text(result.problems.isEmpty ? "Try rotating the image or use a clearer photo." :
                                    result.problems.joined(separator:" "))
                        } actions: {
                            Button("Try again") { attempts += 1 }.buttonStyle(.bordered)
                        }
                    } else { results(result) }
                } else { ProgressView("Scanning on this device…") }
            }
            .navigationTitle("Text & QR").navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement:.topBarLeading) {
                    Button {
                        turns = (turns + 1) % 4
                        attempts += 1
                    } label: { Text("Rotate") }
                    .accessibilityLabel("Rotate and scan")
                }
                ToolbarItem(placement:.confirmationAction) { Button("Done") { dismiss() } }
            }
            .safeAreaInset(edge:.bottom) {
                if copied != nil {
                    Label("Copied for 1 minute",systemImage:"checkmark.circle.fill")
                        .font(.subheadline).padding(12).background(.regularMaterial,in:Capsule()).padding(.bottom)
                }
            }
        }
        .task(id:attempts) {
            result = nil
            let value = await ScanResult.read(image,turns:turns)
            if !Task.isCancelled { result = value }
        }
        .task(id:copied) {
            guard copied != nil else { return }
            do { try await Task.sleep(for:.seconds(2)) } catch { return }
            copied = nil
        }
        .privacySensitive()
        .overlay { if phase != .active { Color(uiColor:.systemBackground).ignoresSafeArea() } }
    }

    private func results(_ value: ScanResult) -> some View {
        List {
            if !value.problems.isEmpty {
                Section {
                    Text(value.problems.joined(separator:" "))
                    Button("Try again") { attempts += 1 }
                }
            }
            if !value.codes.isEmpty {
                Section(value.codes.count == 1 ? "QR code" : "QR codes") {
                    ForEach(value.codes.indices,id:\.self) { i in
                        row(value.codes[i],label:value.codes.count == 1 ? "Copy QR code" : "Copy QR code \(i + 1)")
                    }
                }
            }
            if !value.text.isEmpty {
                Section("Recognized text") { row(.text(value.text),label:"Copy all text") }
            }
        }
    }

    private func row(_ value: ScanResult.Code, label: String) -> some View {
        HStack(alignment:.top,spacing:8) {
            switch value {
            case .text(let text):
                SelectableScanText(value:text) { copied = UUID() }
                    .frame(maxWidth:.infinity,alignment:.leading).padding(.vertical,10)
            case .binary(let data):
                Text("Binary code · \(data.count) bytes").frame(maxWidth:.infinity,alignment:.leading).padding(.vertical,10)
            case .unreadable:
                Text("Unreadable QR code").foregroundStyle(.secondary).padding(.vertical,10)
            }
            if case .unreadable = value {} else {
                Button { ScanClipboard.copy(value); copied = UUID() } label: {
                    Image(systemName:"doc.on.doc").frame(width:44,height:44)
                }.buttonStyle(.borderless).accessibilityLabel(label)
            }
        }.listRowInsets(EdgeInsets(top:6,leading:16,bottom:6,trailing:6))
    }
}
