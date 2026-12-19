import AppKit

/// AppKit gives split items a different material from standalone glass.
/// Each pane hosts one system item. The enclosing window owns its position
/// and divider, so either edge can be retargeted during an animation.
open class MaterialPane: Surface {
    public enum Role { case sidebar, inspector }
    public let content = Surface()
    private let split = NSSplitViewController()
    private var sidebarHeader: NSView?
    private var fallback: SidebarEdge?

    public init(_ role: Role = .sidebar) {
        super.init()
        clipsToBounds = true
        let controller = NSViewController()
        controller.view = content
        let item =
            switch role {
            case .sidebar: NSSplitViewItem(sidebarWithViewController: controller)
            case .inspector: NSSplitViewItem(inspectorWithViewController: controller)
            }
        item.canCollapse = false
        item.minimumThickness = NSSplitViewItem.unspecifiedDimension
        item.maximumThickness = NSSplitViewItem.unspecifiedDimension
        split.splitView.isVertical = true
        split.addSplitViewItem(item)
        addSubview(split.view)
    }
    public required init?(coder: NSCoder) { nil }

    /// A native split item accessory extends AppKit's scroll edge below
    /// a pinned control, keeping the scroll view as tall as the whole pane.
    public func setSidebarHeader(_ header: NSView, height: CGFloat) {
        sidebarHeader = header
        if #available(macOS 26, *) {
            let accessory = NSSplitViewItemAccessoryViewController()
            accessory.automaticallyAppliesContentInsets = false
            if #available(macOS 26.1, *) { accessory.preferredScrollEdgeEffectStyle = .soft }
            header.heightAnchor.constraint(equalToConstant: height).isActive = true
            accessory.view = header
            split.splitViewItems.first?.topAlignedAccessoryViewControllers = [accessory]
        } else {
            content.addSubview(header)
        }
    }

    public func layoutSidebar<ID>(_ list: NavigationList<ID>, below height: CGFloat) {
        list.topPadding = height
        list.frame = bounds
        // An embedded sample has no real window toolbar above its list.
        if #available(macOS 26, *), enclosingScrollView == nil {
            fallback?.removeFromSuperview()
            fallback = nil
        } else {
            if fallback == nil {
                let edge = SidebarEdge()
                content.addSubview(edge, positioned: .above, relativeTo: list)
                fallback = edge
            }
            fallback?.place(0, 0, bounds.width, height)
            if let header = sidebarHeader, header.superview === content {
                let top = ToolbarLayout(in: window).height
                header.place(0, top, bounds.width, height - top)
            }
        }
    }

    open override func layout() {
        super.layout()
        if split.view.frame != bounds { split.view.frame = bounds }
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

@MainActor protocol FrameReceiver: AnyObject {
    func advance(to time: CFTimeInterval, reduceMotion: Bool)
}

@MainActor final class FrameClock: NSObject {
    private weak var receiver: (any FrameReceiver)?
    private var link: CADisplayLink?

    static func canAnimate(_ view: NSView) -> Bool {
        view.window?.isVisible == true && !view.inLiveResize
            && !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
    }

    static func easeOut(_ t: Double) -> CGFloat {
        1 - pow(1 - min(1, max(0, t)), 3)
    }

    func start(in view: NSView, receiver: any FrameReceiver) {
        guard link == nil else { return }
        self.receiver = receiver
        let timer = view.displayLink(target: self, selector: #selector(tick(_:)))
        timer.add(to: .main, forMode: .common)
        link = timer
    }

    @objc private func tick(_ timer: CADisplayLink) {
        guard let receiver else {
            stop()
            return
        }
        receiver.advance(
            to: timer.targetTimestamp, reduceMotion: NSWorkspace.shared.accessibilityDisplayShouldReduceMotion)
    }

    func stop() {
        link?.invalidate()
        link = nil
        receiver = nil
    }
}

/// Both widths share an eased timeline so a compact window can swap panes
/// without squeezing the editor. A reversal starts at the last displayed frame.
@MainActor private struct PanelSlide {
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
        let eased = FrameClock.easeOut(t)
        return CGPoint(x: from.x + (to.x - from.x) * eased, y: from.y + (to.y - from.y) * eased)
    }
}

@MainActor public final class PanelMotion: NSObject, FrameReceiver {
    private let clock = FrameClock()
    private var slide: PanelSlide?
    public private(set) var target = CGPoint.zero
    public private(set) var value = CGPoint.zero
    public var changed: () -> Void = {}
    public override init() { super.init() }

    public func move(to destination: CGPoint, in view: NSView, animated: Bool) {
        let animate = animated && FrameClock.canAnimate(view)
        if target == destination && (value == target || animate) { return }
        guard animate, value != destination else {
            target = destination
            finish()
            return
        }
        beginSlide(to: destination, at: CACurrentMediaTime())
        clock.start(in: view, receiver: self)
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
        clock.stop()
        slide = nil
        if value != target {
            value = target
            changed()
        }
    }
}
