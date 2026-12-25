import SwiftUI
import UIKit

/// The microphone beside an empty message field. Only the press is measured here, in the window: what is drawn
/// moves and shrinks under the finger.
struct VoiceMicButton: View {
    @ObservedObject var voice: VoiceInput
    @Environment(\.isEnabled) private var enabled

    var body: some View {
        Image(systemName:"mic.fill").shown().font(.title2).foregroundStyle(enabled ? AnyShapeStyle(.tint) : AnyShapeStyle(.tertiary)).frame(width:40,height:40)
            .opacity(voice.recording ? 0 : 1)
            .accessibilityElement(children:.ignore).accessibilityLabel("Record voice message").accessibilityAddTraits(.isButton)
            .accessibilityAction { voice.pressWithoutHolding() }
            .overlay { VoicePress(voice:voice).accessibilityHidden(true) }
    }
}

private struct VoicePress: UIViewRepresentable {
    let voice: VoiceInput

    func makeCoordinator() -> Touch { Touch(voice) }

    func makeUIView(context: Context) -> UIView {
        let view = UIView()
        let hold = UILongPressGestureRecognizer(target:context.coordinator,action:#selector(Touch.held))
        hold.minimumPressDuration = 0.19
        hold.allowableMovement = .greatestFiniteMagnitude
        let tap = UITapGestureRecognizer(target:context.coordinator,action:#selector(Touch.tapped))
        view.addGestureRecognizer(hold)
        view.addGestureRecognizer(tap)
        return view
    }

    func updateUIView(_ view: UIView, context: Context) {}

    @MainActor final class Touch: NSObject {
        private let voice: VoiceInput
        private var start = CGPoint.zero
        private var last = (place:CGPoint.zero,time:0.0)
        private var speed = CGSize.zero
        init(_ voice: VoiceInput) { self.voice = voice }

        @objc func tapped() { voice.explain() }

        @objc func held(_ press: UILongPressGestureRecognizer) {
            let place = press.location(in:press.view?.window)
            let time = CACurrentMediaTime()
            let way = CGSize(width:place.x - start.x,height:place.y - start.y)
            switch press.state {
            case .began:
                start = place
                last = (place,time)
                speed = .zero
                voice.press()
            case .changed:
                let past = max(time - last.time,0.004)
                speed = CGSize(width:(place.x - last.place.x) / past,height:(place.y - last.place.y) / past)
                last = (place,time)
                voice.slide(way)
            case .ended: voice.release(way,speed:time - last.time > 0.1 ? .zero : speed)
            // Something covered the screen. What was said so far isn't lost.
            case .cancelled, .failed: voice.lock()
            default: break
            }
        }
    }
}

/// Lies over the message field while recording and while a recording waits to be sent.
struct VoiceRow: View {
    @ObservedObject var voice: VoiceInput
    let chat: String
    @ObservedObject private var motion: VoiceMotion

    init(voice: VoiceInput, chat: String) {
        self.voice = voice
        self.chat = chat
        motion = voice.motion
    }

    var body: some View {
        Group {
            if voice.stage == .kept, let take = voice.take { VoicePreview(voice:voice,motion:motion,take:take,chat:chat) }
            else { recording }
        }.frame(height:40)
    }

    private var recording: some View {
        ZStack {
            HStack(spacing:8) {
                TimelineView(.animation(minimumInterval:1 / 15)) { time in
                    let beat = time.date.timeIntervalSinceReferenceDate.truncatingRemainder(dividingBy:1.2) / 1.2
                    Circle().fill(.red).frame(width:10,height:10).opacity(abs(beat * 2 - 1))
                }.frame(width:10,height:10).accessibilityHidden(true)
                Text(verbatim:voiceTime(motion.time) + String(format:",%02d",Int(motion.time * 100) % 100)).shown()
                    .font(.system(size:15).monospacedDigit())
                    .accessibilityLabel("Recording").accessibilityValue(voiceTime(motion.time))
                Spacer()
            }.padding(.horizontal,14)
            if voice.stage == .locked {
                Button(words:"Cancel") { voice.cancel() }.font(.system(size:17)).frame(minWidth:90,minHeight:40)
                    .accessibilityLabel("Cancel recording")
            } else {
                HStack(spacing:6) {
                    Image(systemName:"chevron.left").shown().font(.system(size:12,weight:.medium))
                    Words("Slide to cancel").font(.system(size:14))
                }
                .foregroundStyle(.secondary).offset(x:motion.slide.width * 0.5)
                .opacity(1 - min(1,Double(-motion.slide.width) / 150)).accessibilityHidden(true)
            }
        }
        .frame(maxWidth:.infinity,maxHeight:.infinity)
        .background(.background,in:RoundedRectangle(cornerRadius:20))
    }
}

/// The large round button under the finger, and above it the lock.
struct VoiceKnob: View {
    @ObservedObject var voice: VoiceInput
    @ObservedObject private var motion: VoiceMotion
    @Environment(\.accessibilityReduceMotion) private var reduced

    init(voice: VoiceInput) {
        self.voice = voice
        motion = voice.motion
    }

    private var locked: Bool { voice.stage == .locked }
    private var lockness: Double { locked ? 1 : min(1,max(0,Double(-motion.slide.height) / 105)) }

    var body: some View {
        ZStack {
            Button { voice.send() } label: {
                ZStack {
                    if reduced { Circle().fill(.tint).frame(width:104,height:104) }
                    else { VoiceBlobs(level:motion.level).frame(width:220,height:220).allowsHitTesting(false) }
                    Image(systemName:locked ? "arrow.up" : "mic.fill").shown().font(.system(size:26,weight:.semibold)).foregroundStyle(.white)
                        .contentTransition(.symbolEffect(.replace))
                }
                .frame(width:110,height:110).contentShape(Circle())
            }
            .buttonStyle(.plain).allowsHitTesting(locked).accessibilityLabel("Send").accessibilityHidden(!locked)
            .scaleEffect(min(1,max(0.4,1 + motion.slide.width / 300)))
            .offset(x:motion.slide.width)
            .animation(.linear(duration:0.05),value:motion.slide)
            panel.offset(y:-122)
        }
        .animation(.easeInOut(duration:0.3),value:locked)
    }

    private var panel: some View {
        Button { voice.keep() } label: {
            ZStack {
                if locked { Image(systemName:"pause.fill").shown().font(.system(size:17,weight:.semibold)) }
                else {
                    VStack(spacing:9 * (1 - lockness)) {
                        Image(systemName:lockness > 0.6 ? "lock.fill" : "lock.open.fill").shown().font(.system(size:17))
                        if lockness < 0.6 {
                            Image(systemName:"chevron.up").shown().font(.system(size:12,weight:.semibold)).opacity(1 - 1.6 * lockness)
                        }
                    }
                }
            }
            .foregroundStyle(.tint).frame(width:40,height:72 - 32 * lockness)
            .background(.regularMaterial,in:Capsule()).overlay(Capsule().stroke(.separator,lineWidth:0.5))
            .contentShape(Capsule())
        }
        .buttonStyle(.plain).allowsHitTesting(locked).accessibilityLabel("Pause recording").accessibilityHidden(!locked)
        .opacity(1 - min(1,Double(-motion.slide.width) / 100))
    }
}

/// Telegram's three shapes that swell with the voice, drawn in the app's tint.
private struct VoiceBlobs: UIViewRepresentable {
    let level: Double

    func makeCoordinator() -> Shapes { Shapes() }

    func makeUIView(context: Context) -> UIView {
        let view = UIView()
        for shape in context.coordinator.all { view.layer.addSublayer(shape.layer) }
        return view
    }

    func updateUIView(_ view: UIView, context: Context) {
        CATransaction.begin()
        CATransaction.setAnimationDuration(1 / 30)
        for shape in context.coordinator.all {
            shape.layer.fillColor = view.tintColor.withAlphaComponent(shape.alpha).cgColor
            shape.layer.position = CGPoint(x:110,y:110)
            let size = shape.small + (shape.large - shape.small) * level
            shape.layer.transform = CATransform3DMakeScale(size,size,1)
            shape.speed = max(shape.speed,level)
        }
        CATransaction.commit()
        for shape in context.coordinator.all where !shape.moving && view.window != nil { shape.move(in:view) }
    }

    @MainActor final class Shapes {
        let all = [Shape(0.57,1,0.15,points:8),Shape(0.52,0.87,0.3,points:8),Shape(0.45,0.55,1,points:0)]
    }

    @MainActor final class Shape {
        let layer = CAShapeLayer()
        let small: Double, large: Double, alpha: Double
        var speed = 0.0
        private(set) var moving = false
        private let points: Int

        init(_ small: Double, _ large: Double, _ alpha: Double, points: Int) {
            self.small = small
            self.large = large
            self.alpha = alpha
            self.points = points
            if points == 0 {
                layer.path = CGPath(ellipseIn:CGRect(x:-110,y:-110,width:220,height:220),transform:nil)
                moving = true
            }
        }

        private func next() -> CGPath {
            let angle = CGFloat.pi * 2 / CGFloat(points)
            let around = TelegramBlob.blob(pointsCount:points,randomness:1).map { CGPoint(x:$0.x * 220,y:$0.y * 220) }
            return UIBezierPath.smoothCurve(through:around,length:220,smoothness:(4 / 3) * tan(angle / 4) / sin(angle / 2) / 2).cgPath
        }

        func move(in view: UIView) {
            guard view.window != nil, UIApplication.shared.applicationState == .active else { moving = false; return }
            moving = true
            let from = layer.path ?? next()
            let to = next()
            layer.path = to
            CATransaction.begin()
            CATransaction.setCompletionBlock { [weak self, weak view] in
                MainActor.assumeIsolated {
                    self?.moving = false
                    if let self, let view { self.move(in:view) }
                }
            }
            let turn = CABasicAnimation(keyPath:"path")
            turn.fromValue = from
            turn.toValue = to
            turn.duration = 1 / (0.9 + 3.1 * speed)
            turn.timingFunction = CAMediaTimingFunction(name:.easeInEaseOut)
            layer.add(turn,forKey:"path")
            CATransaction.commit()
            speed = 0
        }
    }
}

/// A recording that waits to be sent: listen to it, cut it at both ends, or throw it away.
struct VoicePreview: View {
    let voice: VoiceInput
    @ObservedObject var motion: VoiceMotion
    let take: VoiceTake
    let chat: String
    @ObservedObject private var player = VoicePlayer.shared
    @State private var grabbed: ClosedRange<Double>?
    private static let handle: CGFloat = 16

    private var current: Bool { player.id == VoiceInput.sound(chat) }
    private var used: Double { take.length * (motion.part.upperBound - motion.part.lowerBound) }

    var body: some View {
        HStack(spacing:4) {
            Button { voice.delete() } label: { Image(systemName:"trash").shown().font(.title3).frame(width:40,height:40).contentShape(Rectangle()) }
                .buttonStyle(.plain).foregroundStyle(.tint).accessibilityLabel("Delete recording")
            GeometryReader { room in strip(room.size.width) }.frame(height:34)
        }
    }

    private func strip(_ width: CGFloat) -> some View {
        // The handles stand outside of what they keep.
        let track = max(1,width - 2 * Self.handle)
        let left = track * motion.part.lowerBound
        let right = track * motion.part.upperBound
        let kept = right - left + 2 * Self.handle
        return ZStack(alignment:.leading) {
            Capsule().fill(.background)
            VoiceBars(levels:take.levels).fill(.secondary.opacity(0.5)).frame(width:track,height:13).offset(x:Self.handle)
            Capsule().fill(.tint).frame(width:kept).offset(x:left)
            TimelineView(.animation(minimumInterval:1 / 30,paused:!(current && player.playing))) { _ in
                let done = current ? player.time / take.length : motion.part.upperBound
                ZStack(alignment:.leading) {
                    VoiceBars(levels:take.levels).fill(.white.opacity(0.5))
                    VoiceBars(levels:take.levels).fill(.white).mask(alignment:.leading) { Rectangle().frame(width:track * min(max(done,0),1)) }
                }
            }
            .frame(width:track,height:13)
            .mask(alignment:.leading) { Rectangle().frame(width:right - left).offset(x:left) }
            .offset(x:Self.handle)
            Button { voice.listen() } label: {
                HStack(spacing:4) {
                    Image(systemName:current && player.playing ? "pause.fill" : "play.fill").shown().font(.system(size:11))
                    TimelineView(.animation(minimumInterval:0.25,paused:!(current && player.playing))) { _ in
                        Text(verbatim:voiceTime(current ? player.time - take.length * motion.part.lowerBound : used)).shown()
                            .font(.system(size:13,weight:.semibold).monospacedDigit())
                    }
                }
                .foregroundStyle(.white).frame(width:63,height:22).background(.tint,in:Capsule()).background(.white.opacity(0.4),in:Capsule())
                .overlay(Capsule().fill(.white.opacity(0.12)))
                .frame(width:max(63,right - left),height:34).contentShape(Rectangle())
            }
            .buttonStyle(.plain).offset(x:Self.handle + (left + right) / 2 - max(63,right - left) / 2)
            .accessibilityLabel(current && player.playing ? "Pause" : "Play recording").accessibilityValue(voiceTime(used))
            if take.length >= 2 {
                grip(track,atEnd:false).offset(x:left)
                grip(track,atEnd:true).offset(x:right + Self.handle)
            }
        }
        .coordinateSpace(name:"strip")
    }

    private func grip(_ track: CGFloat, atEnd: Bool) -> some View {
        // At least a second, and room for the length between the handles.
        let least = min(1,max(1 / take.length,56 / track))
        func set(_ value: Double, from start: ClosedRange<Double>) {
            motion.part = atEnd ? start.lowerBound...min(1,max(start.lowerBound + least,value))
                : max(0,min(start.upperBound - least,value))...start.upperBound
        }
        return Capsule().fill(.white).frame(width:2,height:11).frame(width:Self.handle,height:34)
            .contentShape(Rectangle().inset(by:-10))
            .highPriorityGesture(DragGesture(minimumDistance:0,coordinateSpace:.named("strip")).onChanged { drag in
                if grabbed == nil { grabbed = motion.part; player.stop() }
                guard let grabbed else { return }
                set((atEnd ? grabbed.upperBound : grabbed.lowerBound) + drag.translation.width / track,from:grabbed)
            }.onEnded { _ in grabbed = nil })
            .accessibilityElement().accessibilityLabel(atEnd ? "End" : "Beginning")
            .accessibilityValue(voiceTime(take.length * (atEnd ? motion.part.upperBound : motion.part.lowerBound)))
            .accessibilityAdjustableAction { way in
                player.stop()
                let step = (way == .increment ? 1 : -1) / take.length
                set((atEnd ? motion.part.upperBound : motion.part.lowerBound) + step,from:motion.part)
            }
    }
}
