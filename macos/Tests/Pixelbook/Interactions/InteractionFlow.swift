import AppKit
import QuartzCore

@testable import LilCodeClient
@testable import Pixelbook

extension InteractionTour {
    /// A wheel event on each display callback, plus typing on every sixth.
    /// Do not sleep between inputs or skip late frames to hit a target rate.
    func continuousInput() async throws {
        let transcript = root.transcript
        let scroll = transcript.scroll
        let editor = root.composer.editor
        transcript.toLatest()
        var lastStart: Double?
        let sustained = ProcessInfo.processInfo.environment["LIL_SUSTAINED"] == "1"
        for i in 0..<(sustained ? 7_200 : 120) {
            let type = i.isMultiple(of: 6)
            // Reverse every half second of inputs without drifting into the top edge.
            let delta = i % 120 < 60 ? -5 : (sustained ? 5 : 4)
            let event = try wheelEvent(delta)
            let expected = editor.string + (type ? "x" : "")
            try await meter.measure(
                type ? "continuous.scrollAndType" : "continuous.scroll", wheel: delta, continuous: i > 0,
                {
                    if let lastStart { meter.observe("continuous.interval", since: lastStart) }
                    lastStart = CACurrentMediaTime()
                    scroll.scrollWheel(with: event)
                    if type {
                        editor.insertText(
                            "x", replacementRange: NSRange(location: editor.string.utf16.count, length: 0))
                    }
                },
                changed: {
                    model.draft.text == expected
                        && editor.string == expected
                        && transcript.views.values.contains {
                            !$0.visibleRect.isEmpty && !$0.isHiddenOrHasHiddenAncestor
                        }
                })
        }
        try await meter.measure(
            "transcript.latest", { transcript.toLatest() },
            changed: {
                transcript.follow && transcript.canvas.frame.height - scroll.documentVisibleRect.maxY < 10
            })
    }

    /// Measure from delivery to the visible model until the first display
    /// callback observing a mounted reply containing that delta. Coalescing
    /// into a subsequent delta is fine as long as the earlier bytes survive.
    func observeStreaming() async throws {
        let transcript = root.transcript
        transcript.toLatest()
        let original = model.outputChanged
        var next: (time: Double, id: UUID, bytes: Int)?
        model.outputChanged = { [weak model] id in
            if next == nil, model?.selected == id, let entry = model?.current?.entries.last,
                case .reply(let text) = entry.block
            {
                next = (CACurrentMediaTime(), entry.id, text.utf8.count)
            }
            original(id)
        }
        defer { model.outputChanged = original }
        for _ in 0..<20 {
            try await meter.settle {
                guard let next else { return false }
                return transcript.views.contains { key, view in
                    guard key.entry == next.id, let reply = view as? MarkdownReply,
                        let bytes = reply.renderedUTF8Count, bytes >= next.bytes,
                        let tail = reply.piece(at: reply.pieceCount - 1)
                    else { return false }
                    return !tail.visibleRect.isEmpty && !tail.isHiddenOrHasHiddenAncestor
                }
            }
            if let next { meter.observe("stream.observedReply", since: next.time) }
            next = nil
        }
    }

    func archiveAndRestore() async throws {
        let id = fixture.movable
        let section = model.threads.first { $0.id == id }?.sectionID
        for archive in [true, false] {
            let menu = sidebar.contextMenu(for: .thread(id))
            guard let item = menu.item(withTitle: archive ? "Archive" : "Restore") else {
                throw ReadingError.message("Missing archive or restore action")
            }
            try await meter.measure(
                archive ? "thread.archive" : "thread.restore",
                {
                    try invoke(item)
                }, changed: { model.threads.first { $0.id == id }?.archived == archive })
        }
        guard model.threads.first(where: { $0.id == id })?.sectionID == section else {
            throw ReadingError.message("Section membership was lost")
        }
        try await meter.settle { sidebar.list.row(for: .thread(id)) != nil }
        guard let row = sidebar.list.row(for: .thread(id)) else { throw ReadingError.message("No restored row") }
        try await meter.measure(
            "sidebar.selectRestored",
            {
                guard row.accessibilityPerformPress() else {
                    throw ReadingError.message("Unselectable restored row")
                }
            }, changed: { model.selected == id && sidebar.list.selectedID == .thread(id) })
        try await toolDisclosure()
    }

    func scrollSidebar() async throws {
        let list = sidebar.list
        let selection = model.selected
        let origin = list.contentView.bounds.minY
        for delta in [96, -96] {
            let wheel = try wheelEvent(delta)
            try await meter.measure(
                delta > 0 ? "sidebar.scroll" : "sidebar.scrollBack", wheel: delta, in: list,
                { list.scrollWheel(with: wheel) },
                changed: {
                    guard model.selected == selection else { return false }
                    let y = list.contentView.bounds.minY
                    return delta > 0 ? y > origin : y <= origin + 0.5
                })
        }
    }

    func toolDisclosure() async throws {
        let transcript = root.transcript
        for (name, index, more) in [
            ("work.expand", 1, true), ("tools.expand", 3, true), ("tool.expand", 4, true),
            ("tool.collapse", 4, false), ("tools.collapse", 3, false), ("work.collapse", 1, false),
        ] {
            try await meter.settle {
                transcript.rows.indices.contains(index) && transcript.views[transcript.rows[index].id] is ToolRow
            }
            let key = transcript.rows[index].id
            guard let row = transcript.views[key] as? ToolRow else {
                throw ReadingError.message("Missing tool row")
            }
            let before = transcript.rows.count
            try await meter.measure(
                "transcript." + name, { row.header.invoke() },
                changed: {
                    guard transcript.rows.indices.contains(index), transcript.rows[index].id == key else {
                        return false
                    }
                    return more ? transcript.rows.count > before : transcript.rows.count < before
                })
        }
    }
}
