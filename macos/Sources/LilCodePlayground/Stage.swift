import AppKit
import LilCode
import LilCodeUI

private final class GridSurface: Surface {
    var grid = true { didSet { needsDisplay = true } }

    override func draw(_ dirtyRect: NSRect) {
        guard grid else { return }
        NSColor.separatorColor.setFill()
        let path = NSBezierPath()
        let step: CGFloat = 18
        for x in stride(from: floor(dirtyRect.minX / step) * step + 9, through: dirtyRect.maxX + 1, by: step) {
            for y in stride(from: floor(dirtyRect.minY / step) * step + 9, through: dirtyRect.maxY + 1, by: step) {
                path.appendOval(in: CGRect(x: x - 0.8, y: y - 0.8, width: 1.6, height: 1.6))
            }
        }
        path.fill()
    }
}

private final class Grip: NSImageView {
    var resize: (CGFloat) -> Void = { _ in }
    var fit: () -> Void = {}
    private var offset: CGFloat = 0
    override var mouseDownCanMoveWindow: Bool { false }
    override func resetCursorRects() { addCursorRect(bounds, cursor: .resizeLeftRight) }
    override func mouseDown(with event: NSEvent) {
        if event.clickCount == 2 {
            fit()
            return
        }
        let x = convert(event.locationInWindow, from: nil).x
        offset = x - bounds.midX
    }
    override func mouseDragged(with event: NSEvent) {
        guard let parent = superview else { return }
        let point = parent.convert(event.locationInWindow, from: nil)
        resize(abs(point.x - offset - parent.bounds.midX) * 2)
    }
}

final class Stage: Surface {
    private let scroll = NSScrollView()
    private let canvas = GridSurface()
    private let bezel = Surface()
    private let left = Grip()
    private let right = Grip()
    private var inset: CGFloat = 0
    private var preferredWidth: CGFloat?
    private(set) var sample: ComponentExample?
    private(set) var contentWidth: CGFloat = 0
    private(set) var range: ClosedRange<CGFloat> = 1...1
    var widthChanged: () -> Void = {}
    var event: (String) -> Void = { _ in }
    var showsGrid: Bool {
        get { canvas.grid }
        set { canvas.grid = newValue }
    }
    var fits: Bool { preferredWidth == nil }

    init() {
        super.init()
        scroll.automaticallyAdjustsContentInsets = false
        scroll.backgroundColor = .underPageBackgroundColor
        scroll.hasHorizontalScroller = true
        scroll.hasVerticalScroller = true
        scroll.autohidesScrollers = true
        scroll.documentView = canvas
        addSubview(scroll)
        canvas.add(bezel, left, right)
        bezel.clipsToBounds = true
        let background = Chrome.windowBackground()
        background.autoresizingMask = [.width, .height]
        bezel.addSubview(background)
        for grip in [left, right] {
            grip.image = NSImage(
                systemSymbolName: "arrow.left.and.right", accessibilityDescription: "Resize preview")
            grip.toolTip = "Drag to resize, double-click to fit"
            grip.resize = { [weak self] span in
                guard let self else { return }
                setWidth(span - 36 - inset * 2)
            }
            grip.fit = { [weak self] in self?.setWidth(nil) }
        }
    }
    required init?(coder: NSCoder) { nil }

    func mount(_ story: ComponentStory, variant: Int, resetWidth: Bool) {
        clear()
        if resetWidth { preferredWidth = nil }
        let next = story.make(variant)
        sample = next
        next.didChange = { [weak self] in self?.event($0) }
        next.needsMeasurement = { [weak self] in self?.needsLayout = true }
        let fullBleed: Set<String> = [
            "transcript", "transcript-stress", "sidebar", "sections", "changes", "accounts", "palette", "divider",
            "panels", "settings",
        ]
        inset = fullBleed.contains(story.id) ? 0 : 24
        bezel.addSubview(next.view)
        needsLayout = true
        layoutSubtreeIfNeeded()
        scroll.contentView.scroll(to: .zero)
        scroll.reflectScrolledClipView(scroll.contentView)
        next.activate()
    }

    func clear() {
        sample?.didChange = { _ in }
        sample?.needsMeasurement = {}
        sample?.stop()
        sample?.view.removeFromSuperview()
        sample = nil
    }

    func setWidth(_ width: CGFloat?) {
        preferredWidth = width.map { min(range.upperBound, max(range.lowerBound, $0.rounded())) }
        needsLayout = true
        layoutSubtreeIfNeeded()
    }

    override func layout() {
        super.layout()
        scroll.frame = bounds
        guard let sample, bounds.width > 0, bounds.height > 0 else { return }
        let viewport = scroll.contentSize
        let minimum = sample.widths.lowerBound
        let maximum = max(minimum, min(sample.widths.upperBound, floor(viewport.width - 72 - inset * 2)))
        range = minimum...maximum
        let width = min(maximum, max(minimum, preferredWidth ?? maximum))
        let height = sample.height(width: width, available: viewport.height - 64 - inset * 2)
        let frameWidth = width + 2 * inset
        let frameHeight = height + 2 * inset
        let docWidth = max(viewport.width, frameWidth + 20)
        let docHeight = max(viewport.height, frameHeight + 50)
        let x = (docWidth - frameWidth) / 2
        let y = (docHeight - frameHeight) / 2
        canvas.place(0, 0, docWidth, docHeight)
        bezel.place(x, y, frameWidth, frameHeight)
        sample.view.place(inset, inset, width, height)
        left.place(bezel.frame.minX - 27, y + frameHeight / 2 - 33, 18, 66)
        right.place(bezel.frame.maxX + 9, y + frameHeight / 2 - 33, 18, 66)
        left.isHidden = x < 28 || maximum == minimum
        right.isHidden = left.isHidden
        contentWidth = width
        widthChanged()
    }
}
