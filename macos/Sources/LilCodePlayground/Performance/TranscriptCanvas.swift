import AppKit
import LilCodeTranscript
import LilCodeUI

/// The only scroll owner for all block types. Geometry, the visible strip and
/// hit testing all refer to the same document offsets. An input event can move
/// the current strip immediately, while the next viewport is prepared.
final class TranscriptCanvas: Surface {
    private(set) var prepared: PreparedTranscript?
    private(set) var selection: TranscriptSelection?
    private var manualTop: CGFloat = 0
    var top: CGFloat { automatic ? (presenter?.top ?? manualTop) : manualTop }
    private var requestedScroll: CGFloat = 0
    private let bar = NSScroller(frame: CGRect(x: 0, y: 0, width: 12, height: 300))
    private var dragStart: TextPosition?
    private var dragPoint = CGPoint.zero
    private var autoScroll: Timer?
    private(set) var presenter: TranscriptPresenter?
    private(set) var displayError: Error?
    var onManual: () -> Void = {}
    private var automatic = false
    private var startTime: Double = 0

    func attachDisplay() {
        guard presenter == nil, displayError == nil, window?.isVisible == true,
            bounds.width > 0, bounds.height > 0
        else { return }
        do {
            let display = try TranscriptPresenter(canvas: self)
            presenter = display
            layerContentsRedrawPolicy = .onSetNeedsDisplay
            pipeline?.stageForDisplay(display.stager)
            display.setAutomatic(automatic, epoch: startTime)
            updatePosition()
        } catch {
            displayError = error
            needsDisplay = true
        }
    }

    func setAutomatic(_ value: Bool, epoch: Double = CACurrentMediaTime()) {
        automatic = value
        startTime = epoch
        presenter?.setAutomatic(value, epoch: epoch)
    }

    func stopDisplay() {
        pipeline?.stageForDisplay(nil)
        presenter?.stop()
        presenter = nil
        layerContentsRedrawPolicy = .duringViewResize
    }

    weak var pipeline: TranscriptPipeline? {
        didSet {
            prepared = nil
            if let presenter { pipeline?.stageForDisplay(presenter.stager) }
            requestedScroll = 0
            selection = nil
            dragStart = nil
            autoScroll?.invalidate()
            needsDisplay = true
        }
    }

    init() {
        super.init(.textBackgroundColor)
        clipsToBounds = true
        bar.scrollerStyle = .overlay
        bar.target = self
        bar.action = #selector(scrollBar)
        bar.setAccessibilityLabel("Transcript position")
        addSubview(bar)
        setAccessibilityRole(.group)
        setAccessibilityLabel("Transcript")
        setAccessibilityElement(true)
    }
    required init?(coder: NSCoder) { nil }

    func show(_ value: PreparedTranscript) {
        prepared = value
        attachDisplay()
        updatePosition()
    }

    private func updatePosition() {
        guard let prepared else { return }
        let frame = prepared.frame
        manualTop = min(frame.upperLimit, max(frame.origin, frame.top + requestedScroll - prepared.consumedScroll))
        bar.knobProportion = min(1, bounds.height / max(1, frame.documentHeight))
        bar.doubleValue = manualTop / max(1, frame.documentHeight - bounds.height)
        bar.isEnabled = frame.documentHeight > bounds.height
        if let presenter { presenter.request(manualTop) } else { needsDisplay = true }
    }

    override func layout() {
        super.layout()
        let width = NSScroller.scrollerWidth(for: .regular, scrollerStyle: .overlay)
        bar.place(bounds.width - width, 0, width, bounds.height)
        attachDisplay()
        presenter?.resize()
    }

    override func draw(_ dirtyRect: NSRect) {
        guard presenter == nil else { return }
        super.draw(dirtyRect)
        guard let frame = prepared?.frame, let context = NSGraphicsContext.current?.cgContext
        else { return }
        let h = CGFloat(frame.image.height) / frame.scale
        context.saveGState()
        context.translateBy(x: 0, y: frame.origin - top + h)
        context.scaleBy(x: 1, y: -1)
        context.draw(frame.image, in: CGRect(x: 0, y: 0, width: frame.viewport.width, height: h))
        context.restoreGState()
    }

    func scroll(_ amount: CGFloat) {
        guard amount.isFinite, amount != 0 else { return }
        if automatic { onManual() }
        requestedScroll += amount
        pipeline?.perform(.scroll(amount))
        updatePosition()
    }

    override func scrollWheel(with event: NSEvent) {
        scroll(-event.scrollingDeltaY * (event.hasPreciseScrollingDeltas ? 1 : 22))
    }

    @objc private func scrollBar() {
        guard let frame = prepared?.frame else { return }
        let limit = max(0, frame.documentHeight - bounds.height)
        switch bar.hitPart {
        case .decrementPage: scroll(-bounds.height * 0.9)
        case .incrementPage: scroll(bounds.height * 0.9)
        default:
            scroll(
                CGFloat(bar.doubleValue) * limit - (frame.top + requestedScroll - (prepared?.consumedScroll ?? 0)))
        }
    }

    override var acceptsFirstResponder: Bool { true }
    override var mouseDownCanMoveWindow: Bool { false }

    func begin(at point: CGPoint) {
        if automatic { onManual() }
        guard let frame = prepared?.frame else { return }
        let documentPoint = CGPoint(x: point.x, y: point.y + top)
        if let tool = frame.blocks.first(where: { $0.expandable && $0.rect.contains(documentPoint) }) {
            pipeline?.perform(.toggle(tool.id))
            return
        }
        dragStart = frame.textPosition(at: documentPoint)
        selection = nil
        pipeline?.perform(.select(nil))
        if dragStart != nil { window?.makeFirstResponder(self) }
    }

    override func mouseDown(with event: NSEvent) { begin(at: convert(event.locationInWindow, from: nil)) }

    func extend(to point: CGPoint) {
        guard let start = dragStart, let frame = prepared?.frame else { return }
        dragPoint = point
        let clipped = CGPoint(x: point.x, y: top + min(bounds.height, max(0, point.y)))
        if let end = frame.textPosition(at: clipped) {
            let next = TranscriptSelection(start, end)
            if selection != next {
                selection = next
                pipeline?.perform(.select(next))
            }
        }
    }

    override func mouseDragged(with event: NSEvent) {
        guard dragStart != nil else { return }
        extend(to: convert(event.locationInWindow, from: nil))
        if dragPoint.y < 0 || dragPoint.y > bounds.height {
            if autoScroll == nil {
                let timer = Timer(timeInterval: 1.0 / 60, repeats: true) { [weak self] _ in
                    MainActor.assumeIsolated { self?.scrollWhileDragging() }
                }
                autoScroll = timer
                RunLoop.main.add(timer, forMode: .common)
            }
        } else {
            autoScroll?.invalidate()
            autoScroll = nil
        }
    }

    private func scrollWhileDragging() {
        let distance = dragPoint.y > bounds.height ? dragPoint.y - bounds.height : dragPoint.y
        scroll(min(30, max(-30, distance / 3)))
        extend(to: dragPoint)
    }

    override func mouseUp(with event: NSEvent) {
        autoScroll?.invalidate()
        autoScroll = nil
        dragStart = nil
    }

    override func viewWillMove(toWindow newWindow: NSWindow?) {
        if newWindow == nil {
            stopDisplay()
            autoScroll?.invalidate()
            autoScroll = nil
        }
        super.viewWillMove(toWindow: newWindow)
    }

    @objc func copy(_ sender: Any?) {
        guard let selection, selection.start != selection.end, let pipeline else { return }
        let pasteboard = NSPasteboard.general
        let count = pasteboard.changeCount
        pipeline.copy(selection) { [weak self, weak pipeline] string in
            guard let self, let pipeline, self.pipeline === pipeline, !string.isEmpty,
                pasteboard.changeCount == count
            else { return }
            pasteboard.clearContents()
            pasteboard.setString(string, forType: .string)
        }
    }

    override func accessibilityChildren() -> [Any]? {
        guard let frame = prepared?.frame, let window else { return [] }
        var visible = [Any]()
        for block in frame.blocks {
            let rect = block.rect.offsetBy(dx: 0, dy: -top).intersection(bounds)
            guard !rect.isNull else { continue }
            let label =
                block.title.isEmpty
                ? frame.lines.filter { $0.id == block.id && $0.rect.offsetBy(dx: 0, dy: -top).intersects(bounds) }
                    .map(\.text).joined(separator: " ")
                : block.title
            let screen = window.convertToScreen(convert(rect, to: nil))
            let element = TranscriptElement()
            element.setAccessibilityParent(self)
            element.setAccessibilityFrame(screen)
            element.setAccessibilityLabel(label)
            element.setAccessibilityRole(
                block.expandable ? .disclosureTriangle : (block.kind == .image ? .image : .staticText))
            if block.expandable {
                element.setAccessibilityExpanded(block.expanded)
                element.press = { [weak self] in self?.pipeline?.perform(.toggle(block.id)) }
            }
            visible.append(element)
        }
        return visible
    }
}

private final class TranscriptElement: NSAccessibilityElement {
    var press: (() -> Void)?
    override func accessibilityPerformPress() -> Bool {
        guard let press else { return false }
        press()
        return true
    }
}
