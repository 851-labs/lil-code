import AppKit
import CoreImage.CIFilterBuiltins

/// Keep clicks off the document behind the title. AppKit renders the scroll
/// edge in a real unified toolbar. Embedded previews and older systems draw it here.
public final class ToolbarBackdrop: Surface {
    private weak var scroll: NSScrollView?
    public private(set) var usesSystemScrollEdge = false
    private let blurRegion = Surface()
    let frost = NSVisualEffectView()
    private let blur = CIFilter.gaussianBlur()
    private let tint = Surface(.white.withAlphaComponent(0.036))
    public let separator = WindowSeparator(.horizontal)
    private var hovered = false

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
        addTrackingArea(
            NSTrackingArea(
                rect: .zero, options: [.inVisibleRect, .mouseEnteredAndExited, .activeInKeyWindow],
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

    /// Once a title is in the window's toolbar, its scroll view owns all
    /// compositing. An empty pane can still respond to the pointer.
    public func useSystemScrollEdge() {
        guard !usesSystemScrollEdge else { return }
        usesSystemScrollEdge = true
        observeScroll()
    }

    public func track(_ document: NSScrollView?) {
        guard scroll !== document else { return }
        scroll = document
        observeScroll()
    }

    private func observeScroll() {
        let center = NotificationCenter.default
        center.removeObserver(self, name: NSView.boundsDidChangeNotification, object: nil)
        blurRegion.removeFromSuperview()
        if let scroll, !usesSystemScrollEdge {
            // A background filter samples its siblings. Keep it beside the
            // document clip view, with the hairline outside its clipped bounds.
            scroll.addSubview(blurRegion)
            needsLayout = true
            scroll.contentView.postsBoundsChangedNotifications = true
            center.addObserver(
                self, selector: #selector(scrolled),
                name: NSView.boundsDidChangeNotification, object: scroll.contentView)
        }
        scrolled()
    }

    @objc private func updateMaterial() {
        let opaque = NSWorkspace.shared.accessibilityDisplayShouldReduceTransparency
        blurRegion.backgroundFilters = opaque || frost.isHidden ? [] : [blur]
        frost.alphaValue = opaque ? 1 : 0.8
    }

    @objc private func scrolled() {
        let needsBlur = !usesSystemScrollEdge && (scroll?.contentView.bounds.minY ?? 0) > 0
        if frost.isHidden == needsBlur {
            blurRegion.isHidden = !needsBlur
            frost.isHidden = !needsBlur
            updateMaterial()
        }
        updateTint(animated: false)
    }

    public override func mouseEntered(with event: NSEvent) {
        hovered = true
        updateTint(animated: true)
    }

    public override func mouseExited(with event: NSEvent) {
        hovered = false
        updateTint(animated: true)
    }

    private func updateTint(animated: Bool) {
        let localHover = hovered && !(usesSystemScrollEdge && scroll != nil)
        let target: CGFloat = localHover || !frost.isHidden ? 1 : 0
        guard tint.alphaValue != target else { return }
        let from = tint.layer?.presentation()?.opacity ?? Float(tint.alphaValue)
        tint.alphaValue = target
        tint.layer?.removeAnimation(forKey: "hover")
        guard animated, from != Float(target), window?.isVisible == true,
            !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
        else { return }
        let fade = CABasicAnimation(keyPath: "opacity")
        fade.fromValue = from
        fade.toValue = target
        fade.duration = target == 1 ? 0.22 : 0.35
        fade.timingFunction = CAMediaTimingFunction(name: .easeInEaseOut)
        tint.layer?.add(fade, forKey: "hover")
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

    public override func scrollWheel(with event: NSEvent) {
        if let scroll { scroll.scrollWheel(with: event) } else { super.scrollWheel(with: event) }
    }
}
