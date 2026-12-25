import AppKit

extension Popper {
    public enum Side: Sendable { case above, below }
    public enum Alignment: Sendable { case leading, center, trailing }

    /// The preferred edge of the trigger and spacing in points. Leading
    /// and trailing follow the trigger's interface direction.
    public struct Placement: Equatable, Sendable {
        public var side: Side
        public var alignment: Alignment
        public var gap: CGFloat
        public var inset: CGFloat

        public init(side: Side = .below, alignment: Alignment = .leading, gap: CGFloat = 4, inset: CGFloat = 8) {
            self.side = side
            self.alignment = alignment
            self.gap = gap
            self.inset = inset
        }

        /// Both input rects and the result use AppKit window coordinates (y increases upward).
        /// Measure the complete menu first, then let a scrolling client fit whole rows
        /// into the available height if neither side has enough room.
        public func frame(
            relativeTo anchor: CGRect, in viewport: CGRect,
            direction: NSUserInterfaceLayoutDirection = .leftToRight,
            sizeThatFits: (CGSize) -> CGSize
        ) -> CGRect? {
            let margin = max(0, inset)
            guard viewport.width > 2 * margin, viewport.height > 2 * margin,
                !anchor.isEmpty, anchor.intersects(viewport)
            else { return nil }
            let area = viewport.insetBy(dx: margin, dy: margin)
            let top = anchor.maxY + max(0, gap)
            let bottom = anchor.minY - max(0, gap)
            let above = area.maxY - top
            let below = bottom - area.minY
            let ideal = sizeThatFits(area.size)
            let preferred = side == .above ? above : below
            let other = side == .above ? below : above
            let flip = preferred < ideal.height && other > preferred
            let placeAbove = (side == .above) != flip
            let available = placeAbove ? above : below
            guard available > 0 else { return nil }
            let fitted =
                ideal.height > available
                ? sizeThatFits(CGSize(width: area.width, height: available)) : ideal
            let width = min(area.width, fitted.width)
            let height = min(available, fitted.height)
            guard width > 0, height > 0 else { return nil }

            let x: CGFloat
            switch alignment {
            case .center:
                x = anchor.midX - width / 2
            case .leading, .trailing:
                let left = (alignment == .leading) == (direction == .leftToRight)
                x = left ? anchor.minX : anchor.maxX - width
            }
            return CGRect(
                x: min(max(x, area.minX), area.maxX - width),
                y: placeAbove ? top : bottom - height,
                width: width, height: height)
        }
    }
}
