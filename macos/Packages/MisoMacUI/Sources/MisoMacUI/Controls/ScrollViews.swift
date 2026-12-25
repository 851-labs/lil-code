import AppKit

extension NSScrollView {
    // Short examples on a scrolling page should not trap the wheel.
    // An overflowing list or editor keeps its own scrolling and momentum.
    func forwardScrollIfContentFits(_ event: NSEvent) -> Bool {
        guard let documentView, documentView.frame.height <= contentSize.height,
            let parent = enclosingScrollView
        else { return false }
        parent.scrollWheel(with: event)
        return true
    }
}

/// A wide block can pan sideways, but the enclosing document owns every vertical gesture.
public final class HorizontalScrollView: NSScrollView {
    private var panning = false

    public init() {
        super.init(frame: .zero)
        drawsBackground = false
        hasHorizontalScroller = true
        hasVerticalScroller = false
        verticalScrollElasticity = .none
        autohidesScrollers = true
        scrollerStyle = .overlay
        automaticallyAdjustsContentInsets = false
    }
    public required init?(coder: NSCoder) { nil }

    public override func scrollWheel(with event: NSEvent) {
        let x = abs(event.scrollingDeltaX)
        let y = abs(event.scrollingDeltaY)
        // Trackpads also send zero-delta events. Send the end of a pan to
        // the same scroller without claiming the start of a vertical swipe.
        let ending = !event.phase.intersection([.ended, .cancelled]).isEmpty || event.momentumPhase == .ended
        if !ending || x + y > 0 {
            panning = x > y && (documentView?.frame.width ?? 0) > contentSize.width
        }
        if panning {
            super.scrollWheel(with: event)
        } else {
            enclosingScrollView?.scrollWheel(with: event)
        }
    }
}

private final class DocumentScrollView: NSScrollView {
    var forwardsAtEdges = false

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if forwardsAtEdges {
            verticalScrollElasticity = enclosingScrollView == nil ? .automatic : .none
        }
    }

    override func scrollWheel(with event: NSEvent) {
        if forwardScrollIfContentFits(event) { return }
        // An embedded transcript can be taller than its preview. At either
        // limit the page should start moving on the very first outward tick.
        if forwardsAtEdges, let parent = enclosingScrollView, let documentView {
            let dy = documentView.isFlipped ? event.scrollingDeltaY : -event.scrollingDeltaY
            let visible = documentVisibleRect
            if (dy > 0 && visible.minY <= documentView.bounds.minY)
                || (dy < 0 && visible.maxY >= documentView.bounds.maxY)
            {
                parent.scrollWheel(with: event)
                return
            }
        }
        super.scrollWheel(with: event)
    }
}

@MainActor public func scrollView(_ document: NSView, forwardsAtEdges: Bool = false) -> NSScrollView {
    let scroll = DocumentScrollView()
    scroll.forwardsAtEdges = forwardsAtEdges
    scroll.drawsBackground = false
    scroll.hasVerticalScroller = true
    scroll.autohidesScrollers = true
    scroll.scrollerStyle = .overlay
    scroll.automaticallyAdjustsContentInsets = false
    scroll.documentView = document
    return scroll
}
