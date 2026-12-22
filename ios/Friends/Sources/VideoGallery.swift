import Foundation

/// Gallery consent is scoped to this call. Automatic follows exactly one presentation.
/// Grid and Pin are explicit user choices and take priority over incoming screen shares.
struct VideoGallery: Equatable {
    enum Layout: Equatable { case automatic, grid, pin(String) }

    private(set) var supported = false
    private(set) var layout: Layout = .automatic
    private(set) var catalog: [VideoSource] = []
    private(set) var primary: VideoSource?
    private var continuing = false

    var presenter: VideoSource? {
        switch layout {
        case .grid: return nil
        case .pin(let id): return catalog.first { $0.id == id }
        case .automatic:
            let screens = catalog.filter { $0.kind == .screen }
            return screens.count == 1 ? screens[0] : nil
        }
    }

    var visible: [VideoSource] {
        if let presenter { return [presenter] }
        guard let primary else { return Array(catalog.prefix(4)) }
        // Stable catalog order even if the primary changes among visible tiles.
        let first = Array(catalog.prefix(4))
        if first.contains(primary) { return first }
        return Array(first.prefix(3)) + [primary]
    }

    mutating func choose(_ next: Layout) {
        if case .pin(let id) = next, !catalog.contains(where:{ $0.id == id }) { return }
        layout = next
    }

    /// A changed mixer or protocol always requires fresh consent.
    mutating func update(_ response: JSON, selection: VideoSelection, ready: Bool) -> Bool {
        let old = self
        supported = selection.multiple && response.flag("video_gallery")
        continuing = response.flag("continuing")
        catalog = supported && ready ? selection.choices : []
        let reset = old.supported != supported || old.continuing != continuing || !ready || catalog.isEmpty
        if reset { layout = .automatic }
        if case .pin = layout, presenter == nil { layout = .automatic }
        primary = catalog.first { matches(response,$0) }
        return reset
    }

    func attach(to fields: inout JSON, viewing: Bool) {
        guard supported else { return }
        fields["video_gallery"] = viewing
        fields["video_focus"] = ""
        if viewing {
            switch layout {
            case .automatic: break
            case .grid: fields["video_grid"] = true
            case .pin(let id): fields["video_focus"] = id
            }
        }
    }

    private func matches(_ frame: JSON, _ source: VideoSource) -> Bool {
        frame.text("video_source") == source.id && frame["video_source_name"] as? String == source.name
            && frame.text("video_kind") == source.kind.rawValue
    }

    /// A stale response to a prior layout request cannot supply another presenter's picture.
    func frames(_ response: JSON) -> [(VideoSource,JSON)] {
        guard let primary, matches(response,primary) else { return [] }
        if let presenter, presenter != primary { return [] }
        var frames = [(primary,response)]
        if presenter == nil {
            let allowed = visible
            for frame in (response["video_tiles"] as? [JSON] ?? []).prefix(3) {
                guard let source = allowed.first(where:{ matches(frame,$0) }),
                      !frames.contains(where:{ $0.0.id == source.id }) else { continue }
                frames.append((source,frame))
            }
        }
        return frames
    }
}

/// Automatic viewing is receive-only during an answered call. Hide applies
/// to this call, including temporary route, presenter and codec changes.
enum VideoViewing {
    case waiting, hidden, automatic, requested

    var active: Bool { self == .automatic || self == .requested }

    func following(_ selection: VideoSelection, gallery: VideoGallery, permitted: Bool) -> VideoViewing {
        guard self != .hidden && self != .requested else { return self }
        guard permitted, selection.focus.isEmpty else { return .waiting }
        if gallery.supported {
            return gallery.layout == .automatic && !gallery.visible.isEmpty ? .automatic : .waiting
        }
        if selection.current?.kind == .camera { return .automatic }
        guard selection.current?.kind == .screen else { return .waiting }
        if selection.multiple && selection.choices.filter({ $0.kind == .screen }).count != 1 { return .waiting }
        return .automatic
    }
}
