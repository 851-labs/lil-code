import AppKit
import LilCodeUI

/// A drag belongs to a single sidebar. No conversation metadata or credentials
/// go onto the pasteboard, and another window cannot reinterpret the view IDs.
@MainActor final class SidebarDrag: NSObject, NSDraggingSource {
    static let type = NSPasteboard.PasteboardType("com.dylanplayer.lil-code.sidebar-conversation")
    struct Destination: Equatable {
        let group: SidebarGroup
        let before: UUID?
    }

    private weak var sidebar: Sidebar?
    private(set) var source: UUID?
    private(set) var destination: Destination?
    private let line = Surface(.controlAccentColor)
    private var link: CADisplayLink?
    private var pointer = CGPoint.zero
    private var velocity: CGFloat = 0

    init(sidebar: Sidebar) {
        self.sidebar = sidebar
        super.init()
        line.setAccessibilityElement(false)
        line.layer?.cornerRadius = 1
    }

    func start(_ id: UUID, event: NSEvent) {
        guard let sidebar, let item = prepare(id) else { return }
        let session = sidebar.beginDraggingSession(with: [item], event: event, source: self)
        session.animatesToStartingPositionsOnCancelOrFail = true
    }

    func prepare(_ id: UUID) -> NSDraggingItem? {
        guard let sidebar, let row = sidebar.list.row(for: .thread(id)),
            let bitmap = row.bitmapImageRepForCachingDisplay(in: row.bounds)
        else { return nil }
        let frame = row.convert(row.bounds, to: sidebar)
        row.cancelHover()
        row.cacheDisplay(in: row.bounds, to: bitmap)
        let image = NSImage(size: frame.size)
        image.addRepresentation(bitmap)
        let marker = NSPasteboardItem()
        guard marker.setString(UUID().uuidString, forType: Self.type), begin(id) else { return nil }
        let item = NSDraggingItem(pasteboardWriter: marker)
        item.setDraggingFrame(frame, contents: image)
        return item
    }

    func draggingSession(_ session: NSDraggingSession, sourceOperationMaskFor context: NSDraggingContext)
        -> NSDragOperation
    {
        context == .withinApplication ? .move : []
    }

    func ignoreModifierKeys(for session: NSDraggingSession) -> Bool { true }

    func draggingSession(_ session: NSDraggingSession, endedAt screenPoint: NSPoint, operation: NSDragOperation) {
        cancel()
    }

    func accepts(_ sender: any NSDraggingInfo) -> Bool {
        source != nil && (sender.draggingSource as? SidebarDrag) === self
    }

    func update(_ sender: any NSDraggingInfo) -> NSDragOperation {
        guard accepts(sender), let sidebar else { return [] }
        return update(at: sidebar.convert(sender.draggingLocation, from: nil))
    }

    // The same point-based path drives AppKit and offscreen interaction tests.
    @discardableResult
    func begin(_ id: UUID) -> Bool {
        guard let sidebar, source == nil, sidebar.canOrganize,
            sidebar.rows.contains(where: { $0.item == .thread(id) && !$0.archived })
        else { return false }
        sidebar.list.finish()
        source = id
        sidebar.update()
        return true
    }

    @discardableResult
    func update(at point: CGPoint) -> NSDragOperation {
        guard let side = sidebar, source != nil, side.canOrganize, side.bounds.contains(point),
            point.y >= side.list.topPadding
        else {
            leave()
            return []
        }
        pointer = point
        let top = point.y - side.list.topPadding
        let bottom = side.bounds.maxY - point.y
        let stationary = velocity == 0
        velocity = max(0, 28 - bottom) - max(0, 28 - top)
        if velocity == 0 {
            stopScrolling()
        } else if stationary {
            // Move on edge entry. Further pointer updates adjust velocity,
            // leaving the display link in charge of subsequent steps.
            let rate = max(60, side.window?.screen?.maximumFramesPerSecond ?? 60)
            let operation = advance(by: 1.0 / Double(rate))
            if velocity != 0, side.window?.isVisible == true {
                let display = side.displayLink(target: self, selector: #selector(scroll(_:)))
                display.add(to: .main, forMode: .common)
                link = display
            }
            return operation
        }
        return indicate(at: point)
    }

    @objc private func scroll(_ sender: CADisplayLink) {
        let time = min(1.0 / 30, sender.targetTimestamp - sender.timestamp)
        advance(by: time)
    }

    @discardableResult
    func advance(by interval: TimeInterval) -> NSDragOperation {
        guard let side = sidebar, let document = side.list.documentView, source != nil,
            velocity != 0
        else {
            stopScrolling()
            return []
        }
        let clip = side.list.contentView
        let limit = max(0, document.bounds.height - clip.bounds.height)
        let y = min(limit, max(0, clip.bounds.minY + interval * velocity * 24))
        if abs(y - clip.bounds.minY) >= 0.25 {
            clip.scroll(to: CGPoint(x: 0, y: y))
            side.list.reflectScrolledClipView(clip)
        } else {
            stopScrolling()
        }
        return indicate(at: pointer)
    }

    private func stopScrolling() {
        link?.invalidate()
        link = nil
        velocity = 0
    }

    private func indicate(at point: CGPoint) -> NSDragOperation {
        guard let side = sidebar, let (target, y) = proposal(at: point) else {
            clearIndicator()
            return []
        }
        destination = target
        if line.superview == nil { side.content.addSubview(line) }
        let edge = max(side.list.topPadding, min(y - 1, side.bounds.maxY - 2))
        line.place(12, edge, side.bounds.width - 24, 2)
        return .move
    }

    private func proposal(at point: CGPoint) -> (Destination, CGFloat)? {
        guard let side = sidebar, let source, side.canOrganize,
            side.bounds.contains(point), point.y >= side.list.topPadding,
            let document = side.list.documentView
        else { return nil }
        let list = side.list
        let y = document.convert(point, from: side).y
        let items = list.items
        var lower = 0
        var upper = items.count
        while lower < upper {
            let mid = lower + (upper - lower) / 2
            guard let rect = list.rect(for: items[mid].id) else { return nil }
            if rect.maxY <= y { lower = mid + 1 } else { upper = mid }
        }
        guard items.indices.contains(lower) else { return nil }
        let item = items[lower]
        guard let rect = list.rect(for: item.id), y >= rect.minY else { return nil }
        let group: SidebarGroup
        let insertion: Int
        switch item.id {
        case .group(let target):
            group = target
            insertion = lower + 1
        case .thread(let id):
            guard id != source, case .group(let parent) = item.parent else { return nil }
            group = parent
            insertion = y < rect.midY ? lower : lower + 1
        }
        let edge = document.convert(CGPoint(x: 0, y: insertion == lower ? rect.minY : rect.maxY), to: side).y
        switch group {
        case .custom, .pinned:
            var anchor: UUID?
            for i in insertion..<items.endIndex {
                guard items[i].parent == .group(group), case .thread(let id) = items[i].id else { break }
                if id != source {
                    anchor = id
                    break
                }
            }
            return (Destination(group: group, before: anchor), edge)
        case .main:
            // Releasing a section assignment never changes a project or host.
            return (Destination(group: .main, before: nil), edge)
        case .archived, .host, .project:
            return nil
        }
    }

    func drop(at point: CGPoint) -> Bool {
        guard let side = sidebar, let source, let destination, proposal(at: point)?.0 == destination else {
            cancel()
            return false
        }
        let edit: ThreadOrganization
        switch destination.group {
        case .pinned: edit = .insertPinned(source, before: destination.before)
        case .custom(let section): edit = .move(source, to: section, before: destination.before)
        case .main: edit = .move(source, to: nil)
        default:
            cancel()
            return false
        }
        cancel(refresh: false)
        side.organize(edit, reveal: source)
        return true
    }

    private func clearIndicator() {
        line.removeFromSuperview()
        destination = nil
    }

    func leave() {
        stopScrolling()
        clearIndicator()
    }

    func cancel(refresh: Bool = true) {
        leave()
        guard source != nil else { return }
        source = nil
        if refresh { sidebar?.update() }
    }
}
