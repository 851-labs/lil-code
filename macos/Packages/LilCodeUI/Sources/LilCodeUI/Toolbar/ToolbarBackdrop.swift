import AppKit
import CoreImage.CIFilterBuiltins

/// Keep clicks off the document behind the title. AppKit renders the scroll
/// edge in a real unified toolbar. Embedded previews and older systems draw it here.
public final class ToolbarBackdrop: Surface {
    private enum Trigger { case initial, hover, scroll }
    private static let systemFadeOut: CFTimeInterval = 0.4

    private weak var scroll: NSScrollView?
    public private(set) var usesSystemScrollEdge = false
    private let blurRegion = Surface()
    let frost = NSVisualEffectView()
    private let blur = CIFilter.gaussianBlur()
    private let tint = Surface(.white.withAlphaComponent(0.036))
    public let separator = WindowSeparator(.horizontal)
    private var hovered = false
    private var scrolled = false
    private var liveScrolling = false
    private let progress = CALayer()
    private weak var edgeMask: CALayer?

    public init() {
        super.init()
        setAccessibilityElement(false)
        blur.radius = 3
        frost.material = .windowBackground
        frost.blendingMode = .withinWindow
        frost.isHidden = true
        blurRegion.clipsToBounds = true
        blurRegion.autoresizingMask = [.width, .maxYMargin]
        blurRegion.isHidden = true
        blurRegion.setAccessibilityElement(false)
        blurRegion.addSubview(frost)
        tint.alphaValue = 0
        updateSeparator()
        tint.addSubview(separator)
        addSubview(tint)
        // Follow the native hover fade too, so a scroll interrupting it
        // can pick up its current opacity without inspecting AppKit's layers.
        progress.opacity = 0
        layer?.addSublayer(progress)
        addTrackingArea(
            NSTrackingArea(
                rect: .zero, options: [.inVisibleRect, .mouseEnteredAndExited, .cursorUpdate, .activeInKeyWindow],
                owner: self, userInfo: nil))
        NSWorkspace.shared.notificationCenter.addObserver(
            self, selector: #selector(updateMaterial),
            name: NSWorkspace.accessibilityDisplayOptionsDidChangeNotification, object: nil)
        updateMaterial()
    }
    public required init?(coder: NSCoder) { nil }

    public override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        updateSeparator()
    }

    private func updateSeparator() {
        let dark = effectiveAppearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
        separator.fill = dark ? .white.withAlphaComponent(0.07) : .separatorColor
    }

    /// AppKit supplies the material and hairline for real window titles.
    public func useSystemScrollEdge() {
        guard !usesSystemScrollEdge else { return }
        usesSystemScrollEdge = true
        observeScroll()
    }

    public func track(_ document: NSScrollView?) {
        guard scroll !== document else { return }
        removeEdgeMask()
        scroll = document
        observeScroll()
    }

    private func observeScroll() {
        let center = NotificationCenter.default
        center.removeObserver(self, name: NSView.boundsDidChangeNotification, object: nil)
        liveScrolling = false
        for name in [NSScrollView.willStartLiveScrollNotification, NSScrollView.didEndLiveScrollNotification] {
            center.removeObserver(self, name: name, object: nil)
            if let scroll, usesSystemScrollEdge {
                center.addObserver(self, selector: #selector(liveScrollChanged(_:)), name: name, object: scroll)
            }
        }
        blurRegion.removeFromSuperview()
        if let scroll {
            scroll.contentView.postsBoundsChangedNotifications = true
            center.addObserver(
                self, selector: #selector(scrollChanged),
                name: NSView.boundsDidChangeNotification, object: scroll.contentView)
        }
        if let scroll, !usesSystemScrollEdge {
            // A background filter samples its siblings. Keep it beside the
            // document clip view, with the hairline outside its clipped bounds.
            scroll.addSubview(blurRegion)
            needsLayout = true
        }
        scrolled = isPastTop
        updateBlur()
        updateFrost(.initial)
    }

    @objc private func updateMaterial() {
        let opaque = NSWorkspace.shared.accessibilityDisplayShouldReduceTransparency
        blurRegion.backgroundFilters = opaque || frost.isHidden ? [] : [blur]
        frost.alphaValue = opaque ? 1 : 0.8
    }

    private var isPastTop: Bool { (scroll?.contentView.bounds.minY ?? 0) > 0 }

    @objc private func liveScrollChanged(_ notification: Notification) {
        liveScrolling = notification.name == NSScrollView.willStartLiveScrollNotification
    }

    @objc private func scrollChanged() {
        let next = isPastTop
        guard next != scrolled else { return }
        scrolled = next
        updateBlur()
        if !hovered { updateFrost(.scroll) }
    }

    private func updateBlur() {
        let needsBlur = !usesSystemScrollEdge && scrolled
        if frost.isHidden == needsBlur {
            blurRegion.isHidden = !needsBlur
            frost.isHidden = !needsBlur
            updateMaterial()
        }
    }

    public override func mouseEntered(with event: NSEvent) {
        guard !hovered else { return }
        hovered = true
        if !scrolled { updateFrost(.hover) }
    }

    public override func mouseExited(with event: NSEvent) {
        guard hovered else { return }
        hovered = false
        if !scrolled { updateFrost(.hover) }
    }

    // The scroll view extends underneath us. Crossing the toolbar edge does
    // not exit its text view, so AppKit can leave the last text or link cursor.
    public override func cursorUpdate(with event: NSEvent) {
        if receivesHover(at: event.locationInWindow) { NSCursor.arrow.set() }
    }

    private func updateFrost(_ trigger: Trigger) {
        let active = hovered || scrolled
        let target: Float = active ? 1 : 0
        let native = usesSystemScrollEdge && scroll != nil
        // A gesture leaves a fading system edge at the top. A hover only
        // needs our mask when it interrupts a scroll transition.
        let maskSystemEdge = native && (trigger == .scroll ? scrolled || liveScrolling : edgeMask != nil)
        let from = progress.presentation()?.opacity ?? progress.opacity
        let residual = tint.layer?.presentation()?.opacity ?? 0
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        defer { CATransaction.commit() }
        removeEdgeMask()
        progress.removeAnimation(forKey: "frost")
        progress.opacity = target
        tint.layer?.removeAnimation(forKey: "frost")
        tint.alphaValue = native ? 0 : CGFloat(target)
        guard trigger != .initial, from != target, FrameClock.canAnimate(self) else { return }

        let fade = CABasicAnimation(keyPath: "opacity")
        fade.fromValue = from
        fade.toValue = target
        if trigger == .scroll {
            fade.duration = active ? 0.15 : 0.20
            // A frame can be composited before the animation starts. Hold
            // the starting opacity there instead of flashing the final edge.
            fade.fillMode = .backwards
        } else if native {
            // Only estimate progress for a possible handoff. AppKit owns
            // the visible rollover, including its timing and accessibility.
            fade.duration = active ? 0.25 : Self.systemFadeOut
        } else {
            fade.duration = active ? 0.22 : 0.35
        }
        fade.timingFunction = CAMediaTimingFunction(name: .easeInEaseOut)
        progress.add(fade, forKey: "frost")
        if maskSystemEdge {
            animateScrollEdge(fade, showing: active)
        } else if !native || trigger == .scroll {
            // A programmatic jump removes the system edge immediately.
            tint.layer?.add(fade, forKey: "frost")
        } else if residual > 0 {
            // A hover can take over halfway through the scroll's fade-out.
            fade.fromValue = residual
            fade.toValue = 0
            tint.layer?.add(fade, forKey: "frost")
        }
    }

    // Fade only the system edge, including its one-backing-pixel rule.
    private func animateScrollEdge(_ fade: CABasicAnimation, showing: Bool) {
        guard let host = scroll?.layer, host.mask == nil, bounds.height > 0 else { return }
        let mask = ScrollEdgeMask()
        let strip = CALayer()
        strip.backgroundColor = NSColor.black.cgColor
        strip.frame.size.height = bounds.height + 1 / host.contentsScale
        let body = CALayer()
        body.backgroundColor = NSColor.black.cgColor
        mask.sublayers = [strip, body]
        mask.frame = host.bounds
        mask.autoresizingMask = [.layerWidthSizable, .layerHeightSizable]
        edgeMask = mask
        host.mask = mask
        CATransaction.setCompletionBlock { [weak host, weak mask] in
            Task { @MainActor in
                if let mask, host?.mask === mask { host?.mask = nil }
            }
        }
        if showing {
            strip.add(fade, forKey: "frost")
        } else {
            // During live scrolling AppKit is already fading out the material.
            // Keep it hidden after our shorter fade until the system finishes.
            strip.opacity = 0
            let exit = CAAnimationGroup()
            exit.animations = [fade]
            exit.duration = Self.systemFadeOut
            exit.fillMode = .backwards
            strip.add(exit, forKey: "frost")
        }
    }

    private func removeEdgeMask() {
        if let edgeMask, let host = scroll?.layer, host.mask === edgeMask { host.mask = nil }
        edgeMask = nil
    }

    public override func layout() {
        super.layout()
        if let scroll, !usesSystemScrollEdge {
            let y = scroll.isFlipped ? 0 : scroll.bounds.height - bounds.height
            blurRegion.frame = CGRect(x: 0, y: y, width: scroll.bounds.width, height: bounds.height)
            frost.frame = blurRegion.bounds
        }
        tint.frame = bounds
        separator.place(0, bounds.height, bounds.width, 1)
    }

    // Don't activate links or buttons that have scrolled under the title.
    public override func hitTest(_ point: NSPoint) -> NSView? {
        super.hitTest(point) == nil ? nil : self
    }

    // The fixed toolbar consumes scrolls even when the document is visible through it.
    public override func scrollWheel(with event: NSEvent) {}
}

// Default layer autoresizing rounds both edges to whole points, exposing
// the Retina separator when a sidebar moves during a fade.
private final class ScrollEdgeMask: CALayer {
    override func resizeSublayers(withOldSize size: CGSize) {
        guard let layers = sublayers, layers.count == 2 else { return }
        let strip = layers[0]
        let body = layers[1]
        strip.frame.size.width = bounds.width
        body.frame = bounds.divided(atDistance: strip.bounds.height, from: .minYEdge).remainder
    }
}
