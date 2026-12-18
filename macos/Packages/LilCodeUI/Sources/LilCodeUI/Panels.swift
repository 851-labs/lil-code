import AppKit

/// The backdrop is a sibling of the controls so the material can sample the desktop
/// while labels keep their normal foreground colors.
public final class PanelBackdrop: NSVisualEffectView {
    public init() {
        super.init(frame: .zero)
        material = .sidebar
        blendingMode = .behindWindow
        state = .followsWindowActiveState
    }

    public required init?(coder: NSCoder) { nil }
}

open class MaterialPane: Surface {
    private let backdrop = PanelBackdrop()
    public init() {
        super.init(.clear)
        clipsToBounds = true
        addSubview(backdrop)
    }
    public required init?(coder: NSCoder) { nil }
    open override func layout() {
        super.layout()
        backdrop.frame = bounds
    }
}

public final class GlassButton: NSButton {
    public var invoke: () -> Void = {}
    public init(_ symbol: String, _ help: String) {
        super.init(frame: NSRect(x: 0, y: 0, width: 36, height: 36))
        title = ""
        toolTip = help
        setAccessibilityLabel(help)
        imagePosition = .imageOnly
        image = NSImage(systemSymbolName: symbol, accessibilityDescription: help)
        symbolConfiguration = .init(pointSize: NSFont.systemFontSize, weight: .medium, scale: .large)
        if #available(macOS 26, *) {
            controlSize = .large
            bezelStyle = .glass
            borderShape = .circle
        } else {
            bezelStyle = .circular
        }
        isBordered = true
        target = self
        action = #selector(pressed)
    }
    public required init?(coder: NSCoder) { nil }
    @objc private func pressed() { invoke() }
}

/// Both widths share an eased timeline so a compact window can swap panes
/// without squeezing the editor. A reversal starts at the last displayed frame.
private struct PanelSlide {
    let from: CGPoint
    let to: CGPoint
    let start: CFTimeInterval
    private var duration: CFTimeInterval {
        let distance = max(abs(to.x - from.x), abs(to.y - from.y))
        return max(0.10, 0.245 * min(1, distance / 240))
    }

    func value(at time: CFTimeInterval) -> CGPoint {
        let t = (time - start) / duration
        if t <= 0 { return from }
        if t >= 1 { return to }
        let eased = 1 - pow(1 - t, 3)
        return CGPoint(x: from.x + (to.x - from.x) * eased, y: from.y + (to.y - from.y) * eased)
    }
}

@MainActor public final class PanelMotion: NSObject {
    private var link: CADisplayLink?
    private var slide: PanelSlide?
    public private(set) var target = CGPoint.zero
    public private(set) var value = CGPoint.zero
    public var changed: () -> Void = {}
    public override init() { super.init() }

    public func move(to destination: CGPoint, in view: NSView, animated: Bool) {
        let animate =
            animated && view.window?.isVisible == true && !view.inLiveResize
            && !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
        if target == destination && (value == target || animate) { return }
        guard animate, value != destination else {
            target = destination
            finish()
            return
        }
        beginSlide(to: destination, at: CACurrentMediaTime())
        if link == nil {
            let timer = view.displayLink(target: self, selector: #selector(tick(_:)))
            timer.add(to: .main, forMode: .common)
            link = timer
        }
    }

    @objc private func tick(_ timer: CADisplayLink) {
        advance(to: timer.targetTimestamp, reduceMotion: NSWorkspace.shared.accessibilityDisplayShouldReduceMotion)
    }

    // Keep the clock separate from AppKit scheduling so offscreen tests can
    // exercise a whole interrupted transition without ordering a window.
    func beginSlide(to destination: CGPoint, at time: CFTimeInterval) {
        target = destination
        slide = PanelSlide(from: value, to: target, start: time)
    }

    func advance(to time: CFTimeInterval, reduceMotion: Bool) {
        guard let slide, !reduceMotion else {
            finish()
            return
        }
        let next = slide.value(at: time)
        if next == target {
            finish()
        } else {
            value = next
            changed()
        }
    }

    public func finish() {
        link?.invalidate()
        link = nil
        slide = nil
        if value != target {
            value = target
            changed()
        }
    }
}
