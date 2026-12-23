import AppKit
import QuartzCore

@testable import LilCodeClient
@testable import Pixelbook

extension InteractionTour {
    /// Exercise the native preview and destination logic directly. The test
    /// never moves the user's pointer or opens a system-wide drag session.
    func dragThreads() async throws {
        let list = sidebar.list
        let drag = sidebar.drag
        let source = fixture.movable
        guard let original = model.threads.first(where: { $0.id == source }),
            let section = original.sectionID, let document = list.documentView
        else { throw ReadingError.message("Missing drag origin") }
        let selected = model.selected
        let draft = root.composer.editor.string
        defer { drag.cancel() }

        func point(_ item: SidebarRow.Item) throws -> CGPoint {
            guard let rect = list.rect(for: item) else { throw ReadingError.message("No drop target") }
            let p = document.convert(.init(x: rect.midX, y: rect.midY - 3), to: sidebar)
            guard sidebar.bounds.contains(p) else { throw ReadingError.message("Drop target offscreen") }
            return p
        }

        func begin(_ group: SidebarGroup) async throws -> CGPoint {
            // An earlier autoscroll can leave Pinned underneath the fixed
            // New Thread header. Start each fresh gesture at the visible top.
            list.finish()
            list.contentView.scroll(to: .zero)
            list.reflectScrolledClipView(list.contentView)
            try await meter.settle {
                guard let row = list.row(for: .thread(source)) else { return false }
                return !row.visibleRect.isEmpty && !row.isHiddenOrHasHiddenAncestor
            }
            var target = CGPoint.zero
            try await meter.measure(
                "drag.begin",
                {
                    let start = CACurrentMediaTime()
                    guard let preview = drag.prepare(source), !preview.draggingFrame.isEmpty else {
                        throw ReadingError.message("Could not begin drag")
                    }
                    meter.observe("drag.prepare", since: start)
                    target = try point(.group(group))
                    guard drag.update(at: target) == .move else { throw ReadingError.message("Missing indicator") }
                }, changed: { drag.source == source && drag.destination?.group == group })
            return target
        }

        _ = try await begin(.pinned)
        let anchor = fixture.history[1].id
        let location = try point(.thread(anchor))
        try await meter.measure(
            "drag.indicate", { drag.update(at: location) },
            changed: { drag.destination?.before == anchor })
        let previous = list.documentVisibleRect.minY
        let edge = CGPoint(x: sidebar.bounds.midX, y: sidebar.bounds.maxY - 2)
        try await meter.measure(
            "drag.autoscroll", { drag.update(at: edge) },
            changed: { list.documentVisibleRect.minY > previous })
        try await meter.measure(
            "drag.cancel", { drag.cancel() },
            changed: { drag.source == nil && drag.destination == nil })
        guard let unchanged = model.threads.first(where: { $0.id == source }),
            !unchanged.pinned, unchanged.sectionID == section
        else { throw ReadingError.message("Cancelled drag changed placement") }

        for group in [SidebarGroup.pinned, .custom(section)] {
            let p = try await begin(group)
            try await meter.measure(
                group == .pinned ? "drag.pin" : "drag.moveToSection",
                {
                    guard drag.drop(at: p) else { throw ReadingError.message("Drop was not accepted") }
                },
                changed: {
                    guard let row = model.threads.first(where: { $0.id == source }) else { return false }
                    return drag.destination == nil && drag.source == nil
                        && sidebar.arrangement.parent(of: row) == group
                })
        }
        guard let current = model.threads.first(where: { $0.id == source }),
            selected == model.selected, draft == root.composer.editor.string, current.project == original.project,
            current.draft.identity == original.draft.identity, current.draft.location == original.draft.location,
            current.draft.access == original.draft.access, current.draft.branch == original.draft.branch
        else { throw ReadingError.message("Reordering changed the thread's destination or draft") }
    }
}
