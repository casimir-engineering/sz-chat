import SwiftUI
import UniformTypeIdentifiers
import Vision
import CoreImage

/// A QR code in a photo.
struct PhotoCode: Identifiable {
    enum Value {
        case text(String)
        case binary(Data)
        case unreadable
    }
    let id: Int
    let value: Value
    /// Where it is in the photo as it is shown: from 0 to 1, from the top left.
    let place: CGRect

    /// Works only on the viewer's size-bounded ImageIO thumbnail, which already accounts for EXIF rotation and mirroring.
    /// Nil if the photo couldn’t be looked through.
    static func find(_ image: CGImage, turns: Int) async -> [PhotoCode]? {
        let orientation: CGImagePropertyOrientation = [.up,.right,.down,.left][turns % 4]
        return await Task.detached(priority:.userInitiated) { () -> [PhotoCode]? in
            var found = [(Value,CGRect)]()
            let qr = VNDetectBarcodesRequest()
            qr.symbologies = [.qr]
            let handler = VNImageRequestHandler(cgImage:image,orientation:orientation)
            do {
                do { try handler.perform([qr]) }
                catch {
                    guard qr.revision != VNDetectBarcodesRequestRevision3 else { throw error }
                    qr.revision = VNDetectBarcodesRequestRevision3
                    qr.symbologies = [.qr]
                    try handler.perform([qr])
                }
                found = (qr.results ?? []).map { code in
                    (code.payloadStringValue.map(Value.text) ?? code.payloadData.map(Value.binary) ?? .unreadable,code.boundingBox)
                }
            } catch {
                // The Vision barcode model may be unavailable, including on Simulator.
                guard let detector = CIDetector(ofType:CIDetectorTypeQRCode,context:nil,options:[CIDetectorAccuracy:CIDetectorAccuracyHigh]) else { return nil }
                let photo = CIImage(cgImage:image).oriented(orientation), bounds = photo.extent
                for case let code as CIQRCodeFeature in detector.features(in:photo) {
                    found.append((code.messageString.map(Value.text) ?? .unreadable,
                                  code.bounds.offsetBy(dx:-bounds.minX,dy:-bounds.minY).applying(CGAffineTransform(scaleX:1 / bounds.width,y:1 / bounds.height))))
                }
            }
            // Vision counts from the bottom. Read out in the order one reads them.
            var turned = [(Value,CGRect)]()
            for (value,box) in found { turned.append((value,CGRect(x:box.minX,y:1 - box.maxY,width:box.width,height:box.height))) }
            turned.sort { a, b in a.1.midY == b.1.midY ? a.1.midX < b.1.midX : a.1.midY < b.1.midY }
            return turned.indices.map { PhotoCode(id:$0,value:turned[$0].0,place:turned[$0].1) }
        }.value
    }
}

@MainActor enum ScanClipboard {
    static func copy(_ value: PhotoCode.Value) {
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

/// What stands in a QR code, to read, select and copy.
struct CodeContent: View {
    let text: String
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var phase
    @State private var copied = false

    var body: some View {
        NavigationStack {
            ScrollView {
                SelectableScanText(value:text) { copied = true }.frame(maxWidth:.infinity,alignment:.leading).padding()
            }
            .screen("QR code").navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement:.topBarLeading) {
                    Button(words:copied ? "Copied" : "Copy") { ScanClipboard.copy(.text(text)); copied = true }
                }
                ToolbarItem(placement:.confirmationAction) { Button(words:"Done") { dismiss() } }
            }
        }
        .presentationDetents([.medium,.large])
        .overlay { if phase != .active { Color(uiColor:.systemBackground).ignoresSafeArea() } }
    }
}
