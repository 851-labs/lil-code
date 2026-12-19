import AppKit

/// AppKit sends tracking events to covered siblings as well as the front view.
/// Clear any existing highlight when an overlay opens under a stationary pointer.
@MainActor public protocol HoverTracking: NSView {
    func cancelHover()
}

extension NSView {
    public func receivesHover(at locationInWindow: NSPoint) -> Bool {
        guard let frame = window?.contentView?.superview else { return false }
        let target = frame.hitTest(frame.convert(locationInWindow, from: nil))
        return target === self || target?.isDescendant(of: self) == true
    }
}

/// Native tooltips have independent tracking areas. Suspend just the tips
/// covered by poppers and palettes, including when a scroll moves their anchors.
@MainActor final class OverlayHover: NSObject {
    private static let windows = NSMapTable<NSWindow, OverlayHover>.weakToStrongObjects()
    private let overlays = NSHashTable<NSView>.weakObjects()
    private var muted: [ObjectIdentifier: Tips] = [:]

    static func show(_ overlay: NSView) {
        guard let window = overlay.window, !overlay.isHiddenOrHasHiddenAncestor else { return }
        let tracking: OverlayHover
        if let current = windows.object(forKey: window) {
            tracking = current
        } else {
            tracking = OverlayHover()
            windows.setObject(tracking, forKey: window)
            NotificationCenter.default.addObserver(
                tracking, selector: #selector(refresh),
                name: NSWindow.didUpdateNotification, object: window)
        }
        tracking.overlays.add(overlay)
        tracking.refresh()
    }

    static func hide(_ overlay: NSView) {
        guard let window = overlay.window, let tracking = windows.object(forKey: window) else { return }
        tracking.overlays.remove(overlay)
        tracking.refresh()
        if tracking.overlays.count == 0 {
            NotificationCenter.default.removeObserver(tracking)
            windows.removeObject(forKey: window)
        }
    }

    @objc private func refresh() {
        var covered: [ObjectIdentifier: Tips] = [:]
        func visit(_ view: NSView, in area: NSRect) {
            guard !view.isHidden, view.frame.intersects(area) else { return }
            let clipped = view.bounds.intersection(view.convert(area, from: view.superview))
            guard !clipped.isEmpty else { return }
            let key = ObjectIdentifier(view)
            var tips = covered[key] ?? muted[key] ?? Tips(view: view)
            if tips.view !== view { tips = Tips(view: view) }
            tips.suspend()
            if tips.label != nil || !tips.segments.isEmpty { covered[key] = tips }
            if let target = view as? HoverTracking, let window = view.window,
                clipped.contains(view.bounds)
                    || clipped.contains(view.convert(window.mouseLocationOutsideOfEventStream, from: nil))
            {
                target.cancelHover()
            }
            for child in view.subviews { visit(child, in: clipped) }
        }
        for overlay in overlays.allObjects where !overlay.isHiddenOrHasHiddenAncestor {
            guard let parent = overlay.superview else { continue }
            let area = overlay.convert(overlay.visibleRect.intersection(overlay.bounds), to: parent)
            for sibling in parent.subviews {
                if sibling === overlay { break }
                visit(sibling, in: area)
            }
        }
        for (id, tips) in muted where covered[id] == nil { tips.restore() }
        muted = covered
    }

    @MainActor private struct Tips {
        weak var view: NSView?
        var label: String?
        var segments: [Int: String] = [:]

        mutating func suspend() {
            guard let view else { return }
            if let text = view.toolTip {
                label = text
                view.toolTip = nil
            }
            guard let control = view as? NSSegmentedControl else { return }
            for i in 0..<control.segmentCount {
                if let text = control.toolTip(forSegment: i) {
                    segments[i] = text
                    control.setToolTip(nil, forSegment: i)
                }
            }
        }

        func restore() {
            if let label, let view, view.toolTip == nil { view.toolTip = label }
            guard let control = view as? NSSegmentedControl else { return }
            for (i, text) in segments where i < control.segmentCount && control.toolTip(forSegment: i) == nil {
                control.setToolTip(text, forSegment: i)
            }
        }
    }
}
