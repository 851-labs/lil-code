import AppKit

extension TranscriptPlayback {
    static var toolExamples: [Conversation] {
        let patch = MockClient.pinnedPatch
        let work = [
            Entry(.prompt("Update the thread list.")),
            Entry(.work(.call(ToolCall(.command("swift test"), detail: "14 tests passed.")))),
            Entry(.work(.call(ToolCall(.edit(patch.path), detail: patch.patch)))),
        ]
        return [
            CodexExample.studies(SampleImages.landscapes), CodexExample.live(SampleImages.windows),
            Conversation(
                project: "lil-code", title: "Review the change", entries: work,
                phase: .waiting(MockClient.review), changes: [patch]),
            Conversation(
                project: "lil-code", title: "Interrupted run", entries: work,
                phase: .failed("The run was interrupted.")),
        ]
    }

    package enum Action: String, CaseIterable, Codable, Sendable {
        case completed, work, searches, collapse, reopen, richAnswer
        case stopped, pan48, images48, running, pan15, images15, mixedCalls, approval, diff, failure
    }

    /// Leave one visible tile unavailable. Deliver the rest in two revisions,
    /// with the trailing half of the strip supplied first.
    private func images(_ items: [ViewedImage], loaded: Bool) -> Bool {
        guard let strip = transcript.views.values.compactMap({ $0 as? ImageStrip }).first else { return false }
        if !loaded {
            strip.scroll.contentView.scroll(to: CGPoint(x: 160, y: 0))
            strip.scroll.reflectScrolledClipView(strip.scroll.contentView)
        }
        let x = strip.scroll.documentVisibleRect.minX
        let first = strip.tiles.keys.sorted().first(where: {
            (strip.tiles[$0]?.frame.intersects(strip.scroll.documentVisibleRect) == true)
        })
        guard let first, x > 0 else { return false }
        // Art is seeded by its position in the full strip. Filtering the
        // descriptors first would change an existing image when others arrive.
        var assets = SampleImages.assets(for: items)
        if loaded {
            assets.images[items[first].id] = nil
        } else {
            for item in items.dropLast(items.count / 2) { assets.images[item.id] = nil }
        }
        assets.openWeb = { _ in }
        transcript.assets = assets
        return strip.items == items && strip.scroll.documentVisibleRect.minX == x
            && (!loaded || (strip.tiles[first]?.isEnabled == false && strip.tiles[first + 1]?.isEnabled == true))
    }

    package func perform(_ action: Action) -> Bool {
        let plan = transcript.plan
        let work = plan.nodes.first { $0.id.part == .work }
        let group = work?.children.first { $0.id.part == .group }
        func toggle(_ id: Transcript.ID?) -> Bool {
            guard let id, let row = transcript.views[id] as? ToolRow else { return false }
            row.header.invoke()
            return true
        }
        func showExamples(_ index: Int) {
            model.perform(.select(model.threads[index].id))
        }
        switch action {
        case .completed:
            move(to: 0)
            return work != nil && transcript.rows.allSatisfy { $0.id.part != .group }
        case .work:
            return toggle(work?.id) && group != nil && transcript.rows.contains { $0.id == group?.id }
        case .searches:
            return toggle(group?.id) && transcript.rows.filter { $0.id.part == .call }.count == 9
        case .collapse:
            return toggle(work?.id) && !transcript.rows.contains { $0.id.part == .call }
        case .reopen:
            return toggle(work?.id) && transcript.rows.filter { $0.id.part == .call }.count == 9
        case .richAnswer:
            latest()
            return following && !replies.isEmpty
        case .stopped, .running:
            showExamples(action == .stopped ? 2 : 3)
            guard let strip = transcript.rows.first(where: { $0.id.part == .images }) else { return false }
            transcript.start(transcript.choices, at: strip.id)
            return (transcript.views[strip.id] as? ImageStrip)?.items.count == (action == .stopped ? 48 : 15)
        case .pan48, .images48: return images(SampleImages.landscapes, loaded: action == .images48)
        case .pan15, .images15: return images(SampleImages.windows, loaded: action == .images15)
        case .mixedCalls:
            guard let mixed = plan.nodes.first(where: { $0.children.count == CodexExample.mixed.count }) else {
                return false
            }
            transcript.start(transcript.choices, at: mixed.id)
            return toggle(mixed.id) && transcript.rows.contains { $0.parent == mixed.id }
        case .approval, .failure:
            showExamples(action == .approval ? 4 : 5)
            return !transcript.footer.isHidden
        case .diff:
            guard let group = plan.nodes.first(where: { $0.id.part == .group }),
                toggle(group.id), toggle(group.children.last?.id)
            else { return false }
            return transcript.rows.contains { $0.id.part == .detail }
        }
    }

    package var textViews: [NSTextView] {
        replies.sorted { $0.frame.minY < $1.frame.minY }.flatMap { reply in
            reply.pieces.compactMap { ($0 as? NSTextView) ?? ($0 as? BlockRow)?.body }
        }
    }

    package var code: NSTextView? { firstCode?.body }
    private var firstCode: BlockRow? {
        for reply in replies {
            if let panel = reply.pieces.first(where: { $0 is BlockRow }) as? BlockRow { return panel }
        }
        return nil
    }

    package func toggleWrap() -> Bool {
        guard let panel = firstCode else { return false }
        let initial = panel.wrapped
        panel.wrap.invoke()
        return panel.wrapped != initial
    }

    package func panCode() -> Bool {
        guard let panel = firstCode else { return false }
        let scroll = panel.codeScroll
        scroll.contentView.scroll(to: CGPoint(x: 120, y: 0))
        scroll.reflectScrolledClipView(scroll.contentView)
        return scroll.documentVisibleRect.minX > 0
    }
}
