import AppKit

/// AppKit gives split items a different material from standalone glass.
/// Each pane hosts one system item. The enclosing window owns its position
/// and divider, so either edge can be retargeted during an animation.
open class MaterialPane: Surface {
    public enum Role { case sidebar, inspector }
    public let content = Surface()
    private let split = NSSplitViewController()
    private var sidebarHeader: (view: NSView, height: CGFloat)?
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
        sidebarHeader = (header, height)
        attachHeader()
    }

    open override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        attachHeader()
    }

    private func attachHeader() {
        // A split item inside a scrolled example has no window toolbar inset.
        // Wait for the hierarchy so its pinned controls clear the sample toolbar.
        guard window != nil, let (header, height) = sidebarHeader, header.superview == nil else { return }
        if #available(macOS 26, *), enclosingScrollView == nil {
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
            if let header = sidebarHeader?.view, header.superview === content {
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
