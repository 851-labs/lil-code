import AppKit

/// Draw one backing pixel inside the pane, leaving the splitter’s larger
/// mouse target intact. NSBox centers its stroke across the pane boundary.
public final class WindowSeparator: Surface {
    private static let splitColor: NSColor = {
        let split = NSSplitView()
        split.dividerStyle = .thin
        return split.dividerColor
    }()

    private let orientation: NSUserInterfaceLayoutOrientation

    /// The splitter owns the intersection so two translucent rules never stack.
    public var endsAtSplitter = false {
        didSet { if oldValue != endsAtSplitter { needsDisplay = true } }
    }

    public init(_ orientation: NSUserInterfaceLayoutOrientation) {
        self.orientation = orientation
        super.init(orientation == .vertical ? Self.splitColor : .separatorColor)
        setAccessibilityElement(false)
    }

    public required init?(coder: NSCoder) { nil }
    public override func hitTest(_ point: NSPoint) -> NSView? { nil }

    public override func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        needsDisplay = true
    }

    func stroke(at scale: CGFloat) -> CGRect {
        let pixel = 1 / scale
        if orientation == .vertical {
            return CGRect(x: bounds.maxX - pixel, y: 0, width: pixel, height: bounds.height)
        }
        return CGRect(x: 0, y: 0, width: max(0, bounds.width - (endsAtSplitter ? pixel : 0)), height: pixel)
    }

    public override func draw(_ dirtyRect: NSRect) {
        fill.setFill()
        stroke(at: window?.backingScaleFactor ?? 1).intersection(dirtyRect).fill()
    }
}
