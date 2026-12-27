import SwiftUI
import UIKit

/// Cut, turn and draw on a photo. Nothing is changed in its file here.
struct PhotoEditor: View {
    let photo: EditedPhoto
    let drawing: Bool
    let close: () -> Void
    let use: (PhotoEdit) -> Void
    @State private var edit: PhotoEdit
    @State private var brush = PhotoBrush.pen
    @State private var ink = 0
    @State private var thick = 0.35

    private static let inks: [(StaticString, UIColor)] = [("Red",UIColor(rgb:0xff3b30)),("Orange",UIColor(rgb:0xff9500)),("Yellow",UIColor(rgb:0xffcc00)),
        ("Green",UIColor(rgb:0x34c759)),("Blue",UIColor(rgb:0x0a84ff)),("Purple",UIColor(rgb:0xaf52de)),("White",.white),("Black",.black)]

    init(photo: EditedPhoto, before: PhotoEdit, drawing: Bool, close: @escaping () -> Void, use: @escaping (PhotoEdit) -> Void) {
        self.photo = photo
        self.drawing = drawing
        self.close = close
        self.use = use
        _edit = State(initialValue:before)
    }

    var body: some View {
        VStack(spacing:8) {
            if drawing {
                DrawArea(photo:photo,edit:edit,brush:brush,ink:Self.inks[ink].1,thick:thick) { edit.lines.append($0) }
                brushes
            } else {
                CropArea(photo:photo,edit:edit) { edit.crop = $0 }
                HStack {
                    sign("rotate.left","Turn left") { edit.turnLeft() }
                    Spacer()
                    Button(words:"Reset") { edit = PhotoEdit(lines:edit.lines) }.disabled(edit.placed).opacity(edit.placed ? 0.35 : 1).frame(minHeight:44)
                    Spacer()
                    sign("arrow.left.and.right.righttriangle.left.righttriangle.right","Mirror") { edit.mirror() }
                }.padding(.horizontal,28)
            }
            HStack {
                Button(action:close) { Words("Cancel").frame(minHeight:44).contentShape(Rectangle()) }
                Spacer()
                Button { use(edit) } label: { Words("Done").bold().frame(minHeight:44).contentShape(Rectangle()) }
            }.padding(.horizontal,20)
        }
        .foregroundStyle(.white)
        .background(Color.black.ignoresSafeArea())
        // A line may begin at the edge of the screen.
        .defersSystemGestures(on:.all)
    }

    private var brushes: some View {
        VStack(spacing:6) {
            HStack(spacing:0) {
                ForEach(Self.inks.indices,id:\.self) { index in
                    Button { ink = index } label: {
                        Circle().fill(Color(uiColor:Self.inks[index].1)).overlay(Circle().stroke(.white.opacity(ink == index ? 1 : 0.35),lineWidth:2))
                            .frame(width:ink == index ? 32 : 24).frame(maxWidth:.infinity,minHeight:44).contentShape(Rectangle())
                    }.buttonStyle(.plain).accessibilityLabel(ScreenCover.own(Self.inks[index].0)).accessibilityAddTraits(ink == index ? .isSelected : [])
                }
            }.padding(.horizontal,10).opacity(brush == .blur ? 0 : 1).disabled(brush == .blur)
            Slider(value:$thick).padding(.horizontal,28).accessibilityLabel("Thickness").accessibilityValue(Text(thick,format:.percent.precision(.fractionLength(0))))
            HStack {
                choice(.pen,"pencil.tip","Pen")
                choice(.marker,"highlighter","Marker")
                choice(.blur,"square.grid.3x3.fill","Blur")
                Spacer()
                sign("arrow.uturn.backward","Undo") { edit.lines.removeLast() }.disabled(edit.lines.isEmpty).opacity(edit.lines.isEmpty ? 0.4 : 1)
            }.padding(.horizontal,16)
        }
    }

    private func choice(_ value: PhotoBrush, _ icon: String, _ name: StaticString) -> some View {
        Button { brush = value } label: {
            VStack(spacing:2) {
                Image(systemName:icon).shown().font(.title3).frame(height:24)
                Words(name).font(.caption)
            }.frame(width:64,height:50).background(brush == value ? Color.white.opacity(0.22) : .clear,in:RoundedRectangle(cornerRadius:12)).contentShape(Rectangle())
        }.buttonStyle(.plain).accessibilityAddTraits(brush == value ? .isSelected : [])
    }

    private func sign(_ icon: String, _ name: StaticString, _ action: @escaping () -> Void) -> some View {
        Button(action:action) { Image(systemName:icon).shown().font(.title2).frame(width:48,height:48).contentShape(Rectangle()) }
            .buttonStyle(.plain).accessibilityLabel(ScreenCover.own(name))
    }
}

private struct DrawArea: View {
    let photo: EditedPhoto
    let edit: PhotoEdit
    let brush: PhotoBrush
    let ink: UIColor
    let thick: Double
    let add: (PhotoLine) -> Void
    @State private var zoom: CGFloat = 1
    @State private var pan = CGSize.zero
    @State private var line: PhotoLine?

    var body: some View {
        GeometryReader { space in
            let room = CGRect(origin:.zero,size:space.size)
            let spot = PhotoSpot(edit.size(photo.size),edit.crop,in:room,zoom:zoom,pan:pan)
            Canvas { context, _ in
                context.clip(to:Path(spot.area))
                photo.draw(context,edit,spot.transform,edit.lines + (line.map { [$0] } ?? []))
            }
            .overlay {
                TouchPad { touch in
                    let back = edit.turned(photo.size).concatenating(spot.transform).inverted()
                    func parts(_ points: [CGPoint]) -> [CGPoint] {
                        points.map { $0.applying(back) }.map { CGPoint(x:$0.x / photo.size.width,y:$0.y / photo.size.height) }
                    }
                    switch touch {
                    case .began(let at):
                        let width = (3 + thick * 45) * (brush == .pen ? 0.5 : brush == .blur ? 1.8 : 1)
                        line = PhotoLine(brush:brush,color:ink,width:width / spot.scale / max(photo.size.width,photo.size.height),points:parts([at]))
                    case .moved(let more): line?.points += parts(more)
                    case .ended:
                        if let line { add(line) }
                        line = nil
                    case .dropped: line = nil
                    case .pinched(let factor, let center, let by):
                        let next = min(6,max(1,zoom * factor))
                        let base = PhotoSpot(edit.size(photo.size),edit.crop,in:room).area
                        let spare = CGSize(width:max(0,(base.width * next - room.width) / 2),height:max(0,(base.height * next - room.height) / 2))
                        let from = CGSize(width:center.x - room.midX,height:center.y - room.midY)
                        let to = CGSize(width:(pan.width - from.width) * next / zoom + from.width + by.width,
                                        height:(pan.height - from.height) * next / zoom + from.height + by.height)
                        zoom = next
                        pan = CGSize(width:min(spare.width,max(-spare.width,to.width)),height:min(spare.height,max(-spare.height,to.height)))
                    }
                }
            }
        }.clipped()
    }
}

/// One finger draws, two move and enlarge.
private struct TouchPad: UIViewRepresentable {
    enum Touch { case began(CGPoint), moved([CGPoint]), ended, dropped, pinched(CGFloat, CGPoint, CGSize) }
    let use: (Touch) -> Void

    func makeUIView(context: Context) -> Pad {
        let view = Pad()
        view.isMultipleTouchEnabled = true
        view.isAccessibilityElement = true
        view.accessibilityLabel = "Photo to draw on"
        view.accessibilityTraits = .allowsDirectInteraction
        return view
    }
    func updateUIView(_ view: Pad, context: Context) { view.use = use }

    final class Pad: UIView {
        var use: ((Touch) -> Void)?
        private var fingers = [UITouch]()
        private var drawing = false

        override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent?) {
            let first = fingers.isEmpty
            fingers += touches
            if first, fingers.count == 1 { drawing = true; use?(.began(fingers[0].location(in:self))) }
            // The line that the first finger began isn’t meant.
            else if drawing { drawing = false; use?(.dropped) }
        }

        override func touchesMoved(_ touches: Set<UITouch>, with event: UIEvent?) {
            if drawing, let finger = fingers.first {
                use?(.moved((event?.coalescedTouches(for:finger) ?? [finger]).map { $0.location(in:self) }))
            } else if fingers.count >= 2 {
                let (a, b) = (fingers[0].location(in:self),fingers[1].location(in:self))
                let (c, d) = (fingers[0].previousLocation(in:self),fingers[1].previousLocation(in:self))
                let before = max(1,hypot(c.x - d.x,c.y - d.y))
                use?(.pinched(hypot(a.x - b.x,a.y - b.y) / before,CGPoint(x:(c.x + d.x) / 2,y:(c.y + d.y) / 2),
                              CGSize(width:(a.x + b.x - c.x - d.x) / 2,height:(a.y + b.y - c.y - d.y) / 2)))
            }
        }

        override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent?) { gone(touches,.ended) }
        override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent?) { gone(touches,.dropped) }

        private func gone(_ touches: Set<UITouch>, _ last: Touch) {
            fingers.removeAll { touches.contains($0) }
            if drawing { drawing = false; use?(last) }
        }
    }
}

struct CropArea: View {
    let photo: EditedPhoto
    let edit: PhotoEdit
    /// All sides stay equal.
    var square = false
    /// Behind what is clear in the photo.
    var ground: Color?
    let change: (CGRect) -> Void
    private struct Hold { let start: CGRect; let area: CGRect; let left, right, top, bottom: Bool }
    @State private var hold: Hold?
    private static let reach: CGFloat = 32
    private static let least: CGFloat = 56

    private func frame(_ area: CGRect) -> CGRect {
        CGRect(x:area.minX + edit.crop.minX * area.width,y:area.minY + edit.crop.minY * area.height,
               width:edit.crop.width * area.width,height:edit.crop.height * area.height)
    }

    var body: some View {
        GeometryReader { space in
            let spot = PhotoSpot(edit.size(photo.size),PhotoEdit.all,in:CGRect(origin:.zero,size:space.size).insetBy(dx:24,dy:24))
            let cut = frame(spot.area)
            Canvas { context, size in
                if let ground { context.fill(Path(spot.area),with:.color(ground)) }
                photo.draw(context,edit,spot.transform,edit.lines)
                var shade = Path(CGRect(origin:.zero,size:size))
                shade.addRect(cut)
                context.fill(shade,with:.color(.black.opacity(0.6)),style:FillStyle(eoFill:true))
                var thirds = Path()
                for part in [1 / 3.0,2 / 3.0] {
                    thirds.move(to:CGPoint(x:cut.minX + cut.width * part,y:cut.minY)); thirds.addLine(to:CGPoint(x:cut.minX + cut.width * part,y:cut.maxY))
                    thirds.move(to:CGPoint(x:cut.minX,y:cut.minY + cut.height * part)); thirds.addLine(to:CGPoint(x:cut.maxX,y:cut.minY + cut.height * part))
                }
                context.stroke(thirds,with:.color(.white.opacity(0.4)),lineWidth:1)
                context.stroke(Path(cut),with:.color(.white),lineWidth:1.5)
                var corners = Path()
                for (x, y, right, down) in [(cut.minX,cut.minY,1.0,1.0),(cut.maxX,cut.minY,-1,1),(cut.minX,cut.maxY,1,-1),(cut.maxX,cut.maxY,-1,-1)] {
                    corners.move(to:CGPoint(x:x + 20 * right,y:y))
                    corners.addLine(to:CGPoint(x:x,y:y))
                    corners.addLine(to:CGPoint(x:x,y:y + 20 * down))
                }
                context.stroke(corners,with:.color(.white),lineWidth:4)
            }
            .contentShape(Rectangle())
            .gesture(DragGesture(minimumDistance:0).onChanged { drag in
                if hold == nil { hold = grip(drag.startLocation,cut,spot.area) }
                if let hold { change(moved(hold,drag.translation)) }
            }.onEnded { _ in hold = nil })
            .accessibilityElement().accessibilityLabel("Drag the corners to cut the photo")
        }
    }

    private func grip(_ at: CGPoint, _ cut: CGRect, _ area: CGRect) -> Hold {
        guard cut.insetBy(dx:-Self.reach,dy:-Self.reach).contains(at) else { return Hold(start:cut,area:.null,left:false,right:false,top:false,bottom:false) }
        var left = abs(at.x - cut.minX) < Self.reach, right = abs(at.x - cut.maxX) < Self.reach
        var top = abs(at.y - cut.minY) < Self.reach, bottom = abs(at.y - cut.maxY) < Self.reach
        if left && right { left = at.x < cut.midX; right = !left }
        if top && bottom { top = at.y < cut.midY; bottom = !top }
        return Hold(start:cut,area:area,left:left,right:right,top:top,bottom:bottom)
    }

    private func moved(_ hold: Hold, _ by: CGSize) -> CGRect {
        let (start, area) = (hold.start,hold.area)
        // Outside the frame there is nothing to hold.
        guard !area.isNull else { return edit.crop }
        func within(_ value: CGFloat, _ low: CGFloat, _ high: CGFloat) -> CGFloat { min(max(value,low),max(low,high)) }
        var (left, right, top, bottom) = (start.minX,start.maxX,start.minY,start.maxY)
        if !hold.left && !hold.right && !hold.top && !hold.bottom {
            let x = within(by.width,area.minX - left,area.maxX - right), y = within(by.height,area.minY - top,area.maxY - bottom)
            (left, right, top, bottom) = (left + x,right + x,top + y,bottom + y)
        } else if square {
            // The corner across from it, or the upper left one, stays.
            let ways = [hold.left ? -by.width : hold.right ? by.width : nil,hold.top ? -by.height : hold.bottom ? by.height : nil].compactMap { $0 }
            let room = min(hold.left ? right - area.minX : area.maxX - left,hold.top ? bottom - area.minY : area.maxY - top)
            let side = within(start.width + (ways.max { abs($0) < abs($1) } ?? 0),min(Self.least,room),room)
            if hold.left { left = right - side } else { right = left + side }
            if hold.top { top = bottom - side } else { bottom = top + side }
        } else {
            // A small photo can be narrower than the least frame.
            let leastX = min(Self.least,area.width), leastY = min(Self.least,area.height)
            if hold.left { left = within(left + by.width,area.minX,right - leastX) }
            if hold.right { right = max(min(right + by.width,area.maxX),min(area.maxX,left + leastX)) }
            if hold.top { top = within(top + by.height,area.minY,bottom - leastY) }
            if hold.bottom { bottom = max(min(bottom + by.height,area.maxY),min(area.maxY,top + leastY)) }
        }
        let x = max(0,(left - area.minX) / area.width), y = max(0,(top - area.minY) / area.height)
        return CGRect(x:x,y:y,width:min(1 - x,(right - left) / area.width),height:min(1 - y,(bottom - top) / area.height))
    }
}
