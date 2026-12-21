import AppKit
import CoreImage.CIFilterBuiltins

/// The transparent title bar keeps splitters and controls in the content view.
/// Composite just the scrolling document below them, never the controls themselves.
public final class ToolbarBackdrop: Surface {
    private weak var scroll: NSScrollView?
    let frost = NSVisualEffectView()
    private let blur = CIFilter.gaussianBlur()
    private let hover = Surface(.white.withAlphaComponent(0.032))
    public let separator = WindowSeparator(.horizontal)
    private var hovered = false

    public init() {
        super.init()
        setAccessibilityElement(false)
        blur.radius = 3
        frost.material = .windowBackground
        frost.blendingMode = .withinWindow
        frost.isHidden = true
        hover.alphaValue = 0
        updateSeparator()
        hover.addSubview(separator)
        add(frost, hover)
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
        // On white the hairline carries the hover state. On dark surfaces
        // the tint is visible too, and AppKit uses a softer separator.
        separator.alphaValue = effectiveAppearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua ? 0.5 : 1
    }

    public func track(_ document: NSScrollView?) {
        guard scroll !== document else { return }
        let center = NotificationCenter.default
        if let scroll {
            center.removeObserver(self, name: NSView.boundsDidChangeNotification, object: scroll.contentView)
        }
        scroll = document
        if let document {
            document.contentView.postsBoundsChangedNotifications = true
            center.addObserver(
                self, selector: #selector(scrolled),
                name: NSView.boundsDidChangeNotification, object: document.contentView)
        }
        scrolled()
    }

    @objc private func updateMaterial() {
        let opaque = NSWorkspace.shared.accessibilityDisplayShouldReduceTransparency
        // Apply the filter to the scroll view's sibling. Clipping that layer
        // confines the live blur to the title bar and leaves the page sharp.
        clipsToBounds = !frost.isHidden
        backgroundFilters = opaque || frost.isHidden ? [] : [blur]
        frost.alphaValue = opaque ? 1 : 0.8
    }

    @objc private func scrolled() {
        let atTop = (scroll?.contentView.bounds.minY ?? 0) <= 0
        guard frost.isHidden != atTop else { return }
        // Cover incoming text on the very first frame, even mid-hover.
        frost.isHidden = atTop
        updateMaterial()
        updateHover(animated: false)
    }

    public override func mouseEntered(with event: NSEvent) {
        hovered = true
        updateHover(animated: true)
    }

    public override func mouseExited(with event: NSEvent) {
        hovered = false
        updateHover(animated: true)
    }

    private func updateHover(animated: Bool) {
        let target: CGFloat = hovered && frost.isHidden ? 1 : 0
        let from = hover.layer?.presentation()?.opacity ?? Float(hover.alphaValue)
        hover.alphaValue = target
        hover.layer?.removeAnimation(forKey: "hover")
        guard animated, from != Float(target), window?.isVisible == true,
            !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
        else { return }
        let fade = CABasicAnimation(keyPath: "opacity")
        fade.fromValue = from
        fade.toValue = target
        fade.duration = hovered ? 0.22 : 0.35
        fade.timingFunction = CAMediaTimingFunction(name: .easeInEaseOut)
        hover.layer?.add(fade, forKey: "hover")
    }

    public override func layout() {
        super.layout()
        frost.frame = bounds
        hover.frame = bounds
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
