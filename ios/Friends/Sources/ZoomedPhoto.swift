import SwiftUI

struct ZoomedPhoto: UIViewRepresentable {
    let image: UIImage
    /// How far it is pulled down while it isn’t zoomed; with a speed once it is let go.
    var pull: ((CGFloat, CGFloat?) -> Void)?
    /// Its text can be selected and its QR codes tapped.
    var reading: PhotoReading?
    let toggle: () -> Void

    func makeUIView(context: Context) -> Viewer {
        let view = Viewer()
        view.delegate = view
        view.backgroundColor = pull == nil ? .black : .clear
        view.showsHorizontalScrollIndicator = false
        view.showsVerticalScrollIndicator = false
        view.contentInsetAdjustmentBehavior = .never
        view.maximumZoomScale = 6
        view.addSubview(view.photo)
        view.photo.contentMode = .scaleAspectFit
        let double = UITapGestureRecognizer(target:view,action:#selector(Viewer.toggleZoom(_:)))
        double.numberOfTapsRequired = 2
        let single = UITapGestureRecognizer(target:view,action:#selector(Viewer.toggleControls(_:)))
        single.require(toFail:double)
        view.double = double
        view.addGestureRecognizer(single)
        view.addGestureRecognizer(double)
        if pull != nil {
            view.addGestureRecognizer(view.pulling)
            view.panGestureRecognizer.require(toFail:view.pulling)
        }
        return view
    }
    func updateUIView(_ view: Viewer, context: Context) {
        view.toggle = toggle
        view.pull = pull
        // The same picture turned the same way is made anew with each update.
        if view.photo.image?.cgImage !== image.cgImage || view.photo.image?.imageOrientation != image.imageOrientation {
            view.close()
            view.photo.image = image
            view.photo.isAccessibilityElement = true
            view.photo.accessibilityLabel = "Photo"
            view.reset()
        }
        if let reading { view.open(reading) } else { view.close() }
    }

    static func dismantleUIView(_ view: Viewer, coordinator: ()) { view.close() }

    final class Viewer: UIScrollView, UIScrollViewDelegate {
        let photo = UIImageView()
        var toggle: (() -> Void)?
        var pull: ((CGFloat, CGFloat?) -> Void)?
        lazy var pulling = UIPanGestureRecognizer(target:self,action:#selector(pulled(_:)))
        private var last = CGSize.zero
        fileprivate weak var double: UITapGestureRecognizer?
        private var words: PhotoLayer?

        fileprivate func open(_ reading: PhotoReading) {
            if words == nil, let image = photo.image {
                words = PhotoLayer(photo,image,reading)
                // Two taps select a word.
                double?.isEnabled = false
            }
            words?.show(reading)
        }

        fileprivate func close() {
            guard let words else { return }
            words.remove()
            self.words = nil
            double?.isEnabled = true
        }

        /// Beside the text and the codes a swipe still turns to the next photo.
        override func hitTest(_ point: CGPoint, with event: UIEvent?) -> UIView? {
            guard let hit = super.hitTest(point,with:event), hit !== self, let words else { return super.hitTest(point,with:event) }
            return words.takes(convert(point,to:photo)) ? hit : self
        }

        override func layoutSubviews() {
            super.layoutSubviews()
            if last != bounds.size { reset(preserve:true) }
        }

        func reset(preserve: Bool = false) {
            guard let image = photo.image, bounds.width > 0, bounds.height > 0 else { return }
            let previous = preserve ? zoomScale : 1
            let middle = CGPoint(x:(contentOffset.x + last.width/2) / max(1,photo.frame.width),
                                 y:(contentOffset.y + last.height/2) / max(1,photo.frame.height))
            last = bounds.size
            setZoomScale(1,animated:false)
            let factor = min(bounds.width/image.size.width,bounds.height/image.size.height)
            photo.frame = CGRect(origin:.zero,size:CGSize(width:image.size.width * factor,height:image.size.height * factor))
            contentSize = photo.bounds.size
            words?.place()
            if previous > 1 { setZoomScale(previous,animated:false) }
            centerPhoto()
            func offset(_ fraction: CGFloat, _ extent: CGFloat, _ viewport: CGFloat) -> CGFloat {
                guard extent > viewport else { return (extent-viewport)/2 }
                return max(0,min(extent-viewport,fraction * extent - viewport/2))
            }
            contentOffset = CGPoint(x:offset(middle.x,photo.frame.width,last.width),
                                    y:offset(middle.y,photo.frame.height,last.height))
        }

        private func centerPhoto() {
            let x = max(0,(bounds.width - photo.frame.width)/2)
            let y = max(0,(bounds.height - photo.frame.height)/2)
            contentInset = UIEdgeInsets(top:y,left:x,bottom:y,right:x)
            photo.accessibilityValue = "\(Int((zoomScale * 100).rounded()))%"
        }

        func viewForZooming(in scrollView: UIScrollView) -> UIView? { photo }
        func scrollViewDidZoom(_ scrollView: UIScrollView) { centerPhoto() }
        override func gestureRecognizerShouldBegin(_ gesture: UIGestureRecognizer) -> Bool {
            guard gesture === pulling else { return super.gestureRecognizerShouldBegin(gesture) }
            let way = pulling.velocity(in:window)
            return zoomScale <= 1.01 && way.y > abs(way.x) && words?.selecting != true
        }
        @objc func pulled(_ gesture: UIPanGestureRecognizer) {
            let way = max(0,gesture.translation(in:window).y)
            switch gesture.state {
            case .changed: pull?(way,nil)
            case .ended: pull?(way,gesture.velocity(in:window).y)
            case .cancelled, .failed: pull?(0,0)
            default: break
            }
        }
        @objc func toggleControls(_ tap: UITapGestureRecognizer) {
            if let words, words.takes(tap.location(in:photo)) { return }
            toggle?()
        }
        @objc func toggleZoom(_ tap: UITapGestureRecognizer) {
            if zoomScale > 1 {
                setZoomScale(1,animated:!UIAccessibility.isReduceMotionEnabled)
            } else {
                let at = tap.location(in:photo)
                let size = CGSize(width:bounds.width/2.5,height:bounds.height/2.5)
                zoom(to:CGRect(x:at.x-size.width/2,y:at.y-size.height/2,width:size.width,height:size.height),
                     animated:!UIAccessibility.isReduceMotionEnabled)
            }
        }
    }
}
