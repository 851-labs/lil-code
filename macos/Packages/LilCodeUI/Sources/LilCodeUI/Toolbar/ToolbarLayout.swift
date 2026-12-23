import AppKit

/// A unified, icon-only title bar has 52 points on recent systems. Use the
/// actual window inset when available, including for title bar hit testing.
public struct ToolbarLayout {
    public static let standardHeight: CGFloat = 52
    public let height: CGFloat
    public var midY: CGFloat { height / 2 }

    @MainActor public init(in window: NSWindow?) {
        if let window, window.styleMask.contains(.fullSizeContentView),
            window.toolbar?.isVisible == true, window.toolbarStyle == .unified,
            window.contentLayoutRect.height > 0
        {
            let inset = window.frame.height - window.contentLayoutRect.maxY
            height = inset >= 36 ? inset : Self.standardHeight
        } else {
            height = Self.standardHeight
        }
    }

    @MainActor public func position(_ control: NSView, x: CGFloat, width: CGFloat = 36) {
        control.place(x, midY - 18, width, 36)
    }
}
