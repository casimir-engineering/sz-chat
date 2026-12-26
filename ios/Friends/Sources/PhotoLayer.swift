import SwiftUI
import VisionKit

/// What the viewer does with the text and the QR codes of a photo.
struct PhotoReading {
    /// Empty until they are found.
    let codes: [PhotoCode]
    let menu: (PhotoCode) -> UIMenu?
    /// Whether the photo has text. Nil if that couldn’t be found out.
    let text: (Bool?) -> Void
}

/// Lies over a photo: the system’s own layer for its text, and a mark on each QR code.
@MainActor final class PhotoLayer {
    private let photo: UIImageView
    private let live = ImageAnalysisInteraction()
    private let marks = Marks()
    private var shown = [Int]()
    private var work: Task<Void,Never>?

    init(_ photo: UIImageView, _ image: UIImage, _ reading: PhotoReading) {
        self.photo = photo
        photo.isUserInteractionEnabled = true
        // Its text and its codes are read out one by one.
        photo.isAccessibilityElement = false
        // Its own button would stand beside the one that opened this.
        live.isSupplementaryInterfaceHidden = true
        marks.frame = photo.bounds
        marks.autoresizingMask = [.flexibleWidth,.flexibleHeight]
        photo.addSubview(marks)
        work = Task { [weak self, live] in
            var found: ImageAnalysis?
            if ImageAnalyzer.isSupported { found = try? await ImageAnalyzer().analyze(image,configuration:.init([.text])) }
            else { try? await Task.sleep(for:.seconds(0.3)) }
            guard !Task.isCancelled, let self else { return }
            let text = found?.hasResults(for:.text) == true
            if text {
                photo.addInteraction(live)
                live.analysis = found
                // An address in the photo opens nothing by itself: the system wouldn’t ask about one that can be mistaken for another.
                live.preferredInteractionTypes = .textSelection
                live.selectableItemsHighlighted = true
                photo.bringSubviewToFront(marks)
            }
            // The system’s layer darkens what isn’t text.
            marks.dims = !text
            reading.text(found == nil ? nil : text)
        }
    }

    func show(_ reading: PhotoReading) {
        guard shown != reading.codes.map(\.id) else { return }
        shown = reading.codes.map(\.id)
        marks.put(reading.codes,reading.menu)
        photo.bringSubviewToFront(marks)
    }

    func place() { marks.setNeedsLayout() }
    var selecting: Bool { live.hasActiveTextSelection }

    /// Whether a tap there, in the photo, is for the text or a code, not for the viewer.
    func takes(_ point: CGPoint) -> Bool { marks.takes(point) || live.hasActiveTextSelection || live.hasInteractiveItem(at:point) || live.hasText(at:point) }

    func remove() {
        work?.cancel()
        live.resetTextSelection()
        photo.removeInteraction(live)
        marks.removeFromSuperview()
        photo.isUserInteractionEnabled = false
        photo.isAccessibilityElement = true
    }

    /// The marks on the QR codes. Everything between them is left to the text below.
    private final class Marks: UIView {
        private var codes = [(PhotoCode,UIButton,UIView)]()
        private let shade = CAShapeLayer()
        var dims = false { didSet { setNeedsLayout() } }

        override init(frame: CGRect) {
            super.init(frame:frame)
            shade.fillColor = UIColor.black.withAlphaComponent(0.45).cgColor
            shade.fillRule = .evenOdd
            layer.addSublayer(shade)
        }
        required init?(coder: NSCoder) { nil }

        func put(_ found: [PhotoCode], _ menu: (PhotoCode) -> UIMenu?) {
            codes.forEach { $0.1.removeFromSuperview() }
            codes = found.compactMap { code in
                guard let menu = menu(code) else { return nil }
                let button = UIButton(type:.custom), mark = UIView()
                mark.isUserInteractionEnabled = false
                mark.backgroundColor = UIColor.tintColor.withAlphaComponent(0.3)
                mark.layer.borderColor = UIColor.white.cgColor
                mark.layer.borderWidth = 2
                mark.layer.cornerRadius = 6
                button.addSubview(mark)
                button.menu = menu
                button.showsMenuAsPrimaryAction = true
                button.accessibilityLabel = "QR code"
                if case .text(let text) = code.value { button.accessibilityValue = text.prefix(200).replacingOccurrences(of:"\n",with:" ") }
                addSubview(button)
                return (code,button,mark)
            }
            setNeedsLayout()
        }

        func takes(_ point: CGPoint) -> Bool { codes.contains { $0.1.frame.contains(convert(point,from:superview)) } }

        override func point(inside point: CGPoint, with event: UIEvent?) -> Bool { codes.contains { $0.1.frame.contains(point) } }

        override func layoutSubviews() {
            super.layoutSubviews()
            let holes = UIBezierPath(rect:bounds)
            for (code,button,mark) in codes {
                let place = CGRect(x:code.place.minX * bounds.width,y:code.place.minY * bounds.height,
                                   width:code.place.width * bounds.width,height:code.place.height * bounds.height).insetBy(dx:-4,dy:-4)
                // A small code can be tapped like any button.
                button.frame = place.insetBy(dx:min(0,(place.width - 44) / 2),dy:min(0,(place.height - 44) / 2))
                mark.frame = convert(place,to:button)
                holes.append(UIBezierPath(roundedRect:place,cornerRadius:6))
            }
            shade.path = holes.cgPath
            shade.isHidden = !dims || codes.isEmpty
        }
    }
}
