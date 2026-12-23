import AppKit

public struct NavigationAction: Equatable {
    public let symbol: String
    public let label: String

    public init(_ symbol: String, _ label: String) {
        self.symbol = symbol
        self.label = label
    }
}

/// Items with children may either disclose on a row click (.group and
/// .heading) or have separate selection and disclosure targets (.item).
public struct NavigationItem<ID: Hashable>: Equatable {
    public enum Role { case item, heading, group }
    public let id: ID
    public var title: String
    public var symbol: String
    public var role: Role
    public var height: CGFloat
    public var subtitle = ""
    public var detail = ""
    public var trailingSymbol = ""
    public var indicator = ""
    public var indicatorColor = NSColor.secondaryLabelColor
    public var toolTip: String?
    public var accessibilityLabel: String?
    public var expanded: Bool?
    public var parent: ID?
    public var indentation: CGFloat = 0
    public var secondary = false
    public var truncatesMiddle = false
    public var symbolColor = NSColor.secondaryLabelColor
    public var symbolSize: CGFloat = NSFont.systemFontSize
    public var actions: [NavigationAction] = []

    public init(_ id: ID, _ title: String, symbol: String = "", role: Role = .item, height: CGFloat = 27) {
        self.id = id
        self.title = title
        self.symbol = symbol
        self.role = role
        self.height = height
    }
}

/// One slot stays in the layout until it has shrunk away. Moving a row
/// closes its old slot and opens a new one. Other rows never cross or overlap.
struct NavigationLayout<ID: Hashable> {
    struct Metrics: Equatable {
        var height: CGFloat
        var contentHeight: CGFloat
        var opacity: CGFloat
        var indent: CGFloat
        var subtitle: CGFloat
        var disclosure: CGFloat

        init(_ item: NavigationItem<ID>) {
            height = item.height
            contentHeight = item.height
            opacity = 1
            indent = item.indentation
            subtitle = item.subtitle.isEmpty ? 0 : 1
            disclosure = item.expanded == true ? 1 : 0
        }

        var collapsed: Self {
            var result = self
            result.height = 0
            result.opacity = 0
            return result
        }

        func interpolating(to end: Self, progress: CGFloat) -> Self {
            if progress >= 1 { return end }
            if progress <= 0 || self == end { return self }
            var value = self
            value.height += (end.height - height) * progress
            value.contentHeight += (end.contentHeight - contentHeight) * progress
            value.opacity += (end.opacity - opacity) * progress
            value.indent += (end.indent - indent) * progress
            value.subtitle += (end.subtitle - subtitle) * progress
            value.disclosure += (end.disclosure - disclosure) * progress
            return value
        }
    }

    struct Slot {
        let key: Int
        var item: NavigationItem<ID>
        var origin: CGFloat = 0
        var from: Metrics
        var current: Metrics
        var target: Metrics
        var begins: CGFloat = 0
        var ends: CGFloat = 1
        var retiring: Bool { target.height == 0 }
        var bottom: CGFloat { origin + current.height }

        mutating func update(_ progress: CGFloat, origin: CGFloat) {
            self.origin = origin
            if progress <= begins {
                current = from
            } else if progress >= ends {
                current = target
            } else {
                current = from.interpolating(to: target, progress: (progress - begins) / (ends - begins))
            }
        }
    }

    private(set) var slots: [Slot] = []
    private(set) var index: [ID: Int] = [:]
    private var serial = 0
    var height: CGFloat { slots.last?.bottom ?? 0 }

    mutating func set(_ items: [NavigationItem<ID>], animated: Bool, viewport: CGRect = .null) {
        // Include departing rows when diffing. Reversing a disclosure reuses
        // those exact slots, with their last height, position and alpha.
        let changes = items.map(\.id).difference(from: slots.map(\.item.id))
        let removed = Set(changes.removals.map(\.offset))
        let inserted = Set(changes.insertions.map(\.offset))
        var result = [Slot]()
        var old = 0
        var next = 0
        result.reserveCapacity(items.count + removed.count)
        while old < slots.count || next < items.count {
            if removed.contains(old) {
                var slot = slots[old]
                old += 1
                if animated && slot.current.height > 0 {
                    slot.from = slot.current
                    slot.target = slot.from.collapsed
                    slot.begins = 0
                    slot.ends = 1
                    result.append(slot)
                }
                continue
            }
            let item = items[next]
            let end = Metrics(item)
            let start: Metrics
            let key: Int
            if inserted.contains(next) {
                serial += 1
                key = serial
                start = end.collapsed
            } else {
                key = slots[old].key
                start = slots[old].current
                old += 1
            }
            result.append(Slot(key: key, item: item, from: start, current: start, target: end))
            next += 1
        }
        slots = result
        if animated { scheduleFolds(in: viewport) }
        rebuildIndex()
        advance(animated ? 0 : 1)
    }

    // Give a contiguous group one moving edge. Allocate the remaining travel
    // in order, so the edge clips only one row at a time. Using deltas from
    // the last frame also works if the direction changes midway through a row.
    private mutating func scheduleFolds(in viewport: CGRect) {
        var y: CGFloat = 0
        var first = 0
        while first < slots.count {
            let closing = slots[first].retiring
            guard closing || slots[first].from.opacity < 1 else {
                y += slots[first].from.height
                first += 1
                continue
            }
            let top = y
            var end = first
            var distance: CGFloat = 0
            while end < slots.count && slots[end].retiring == closing && (closing || slots[end].from.opacity < 1) {
                distance += abs(slots[end].target.height - slots[end].from.height)
                y += slots[end].from.height
                end += 1
            }
            if distance > 0 && end > first + 1 {
                // A long section can be many screens tall. Keep most of
                // the interval for the first screen instead of creating
                // every visible control on the first display tick.
                let visible = top >= viewport.minY && top < viewport.maxY ? viewport.height : distance
                func fraction(_ offset: CGFloat) -> CGFloat {
                    guard distance > visible else { return offset / distance }
                    return 0.9 * min(1, offset / visible) + 0.1 * offset / distance
                }
                var spent: CGFloat = 0
                for i in first..<end {
                    let begin = fraction(spent)
                    spent += abs(slots[i].target.height - slots[i].from.height)
                    let finish = fraction(spent)
                    slots[i].begins = closing ? 1 - finish : begin
                    slots[i].ends = closing ? 1 - begin : finish
                }
            }
            first = end
        }
    }

    mutating func advance(_ progress: CGFloat) {
        if progress >= 1, slots.count != index.count {
            slots.removeAll(where: \.retiring)
            rebuildIndex()
        }
        var y: CGFloat = 0
        for position in slots.indices {
            slots[position].update(progress, origin: y)
            y += slots[position].current.height
        }
    }

    private mutating func rebuildIndex() {
        index.removeAll(keepingCapacity: true)
        for (position, slot) in slots.enumerated() where !slot.retiring {
            index[slot.item.id] = position
        }
    }

    func visible(_ rect: CGRect) -> Range<Int> {
        var start = 0
        var limit = slots.count
        while start < limit {
            let mid = (start + limit) / 2
            if slots[mid].bottom <= rect.minY { start = mid + 1 } else { limit = mid }
        }
        var end = start
        while end < slots.count && slots[end].origin < rect.maxY { end += 1 }
        return start..<end
    }
}

extension CollectionDifference.Change {
    fileprivate var offset: Int {
        switch self {
        case .insert(let offset, _, _), .remove(let offset, _, _): offset
        }
    }
}
