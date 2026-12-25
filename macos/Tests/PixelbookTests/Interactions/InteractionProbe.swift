import AppKit
import DependenciesTestSupport
import MisoMacUI
import QuartzCore
import Testing

@testable import MisoClient
@testable import Pixelbook

/// Deliberately opt in only. Opening windows during a normal test run distorts
/// measurements and must never touch a real Mac app, account or checkout.
@MainActor
@Test(.enabled(if: ProcessInfo.processInfo.environment["MISO_BENCH"] != nil), .dependency(\.uuid, .incrementing))
func nativeInteractions() async throws {
    NSApplication.shared.setActivationPolicy(.accessory)
    // Let AppKit own a real event loop while the test task is suspended.
    // This keeps native tracking, occlusion events and the display link active.
    try await withCheckedThrowingContinuation { (done: CheckedContinuation<Void, Error>) in
        RunLoop.main.perform {
            MainActor.assumeIsolated {
                Task { @MainActor in
                    do {
                        try await runInteractions()
                        done.resume()
                    } catch {
                        FileHandle.standardError.write(Data((error.localizedDescription + "\n").utf8))
                        done.resume(throwing: error)
                    }
                    // Allow the test runner to consume the result before stopping the nested event loop.
                    try? await Task.sleep(for: .milliseconds(50))
                    NSApp.stop(nil)
                    if let wake = NSEvent.otherEvent(
                        with: .applicationDefined, location: .zero, modifierFlags: [], timestamp: 0,
                        windowNumber: 0, context: nil, subtype: 0, data1: 0, data2: 0)
                    {
                        NSApp.postEvent(wake, atStart: true)
                    }
                }
                NSApp.run()
            }
        }
    }
}

@MainActor
private func runInteractions() async throws {
    let env = ProcessInfo.processInfo.environment
    guard let path = env["MISO_BENCH"], path.hasPrefix("/"),
        !FileManager.default.fileExists(atPath: path),
        let agents = env["MISO_AGENTS"].flatMap(Int.init), [0, 500].contains(agents),
        let rounds = env["MISO_ROUNDS"].flatMap(Int.init), (1...100).contains(rounds)
    else {
        throw ReadingError.message("Expected a new output file, 0 or 500 agents and 1...100 rounds.")
    }
    guard
        let screen = NSScreen.screens.max(by: { $0.maximumFramesPerSecond < $1.maximumFramesPerSecond })
    else {
        throw ReadingError.message("A visible display is required")
    }
    let fixture = InteractionFixture()
    let model = try fixture.makeModel(streaming: agents != 0)
    let root = Content(model: model)
    let host = makeWindow(content: root, size: CGSize(width: 1180, height: 800))
    let meter = try InteractionMeter(host, scroll: root.transcript.scroll)
    meter.observeMotion(in: root.sidebar.list)
    defer {
        meter.stop()
        host.close()
        model.changed = {}
        model.outputChanged = { _ in }
        fixture.stop()
    }
    try await show(host, on: screen)
    let feed = fixture.start()
    defer { feed.cancel() }
    try await meter.start()
    let tour = InteractionTour(root: root, host: host, fixture: fixture, meter: meter)
    for i in 0..<rounds { try await tour.round(i) }

    // Exercise the connected-only commands through real window state and
    // a local intent adapter. The same 500 streams keep running throughout.
    try await Task.sleep(for: .milliseconds(100))
    meter.stop()
    host.orderOut(nil)
    let connected = try InteractionProjects()
    defer { connected.close() }
    try await show(connected.host, on: screen)
    try await connected.meter.start()
    for i in 0..<rounds { try await connected.round(i) }
    // Collect the last transaction before the full byte comparison runs on the main actor.
    try await Task.sleep(for: .milliseconds(100))
    feed.cancel()
    let audit = await feed.value
    let report = try await connected.meter.report(
        agents: agents, rounds: rounds, audit: audit, revision: env["MISO_REVISION"] ?? "unknown",
        including: meter)
    try await fixture.verify(audit, model: model)
    try report.save(to: URL(fileURLWithPath: path))
    #expect(!report.occluded && !report.hot && report.screenHz >= 120)
    #expect(report.samples.count >= 20 * rounds)
}

@MainActor
private func show(_ host: NSWindow, on screen: NSScreen) async throws {
    host.title = "Pixelbook · Interaction timing"
    host.ignoresMouseEvents = true
    host.collectionBehavior = [.transient, .ignoresCycle]
    host.isExcludedFromWindowsMenu = true
    let area = screen.visibleFrame
    host.setFrameOrigin(NSPoint(x: (area.midX - 590).rounded(), y: (area.midY - 400).rounded()))
    host.orderFrontRegardless()
    let end = CACurrentMediaTime() + 3
    while !host.occlusionState.contains(.visible) {
        guard CACurrentMediaTime() < end else {
            throw ReadingError.message("Benchmark window is covered")
        }
        try await Task.sleep(for: .milliseconds(8))
    }
}

@MainActor
struct InteractionTour {
    let root: Content
    let host: NSWindow
    let fixture: InteractionFixture
    let meter: InteractionMeter
    var sidebar: Sidebar { root.sidebar }
    var model: ConversationModel { root.model }

    func round(_ i: Int) async throws {
        try await meter.measure("control", {}, changed: { true })
        for index in [1, 0] {
            let thread = fixture.history[index]
            guard let row = sidebar.list.row(for: .thread(thread.id)) else {
                throw ReadingError.message("Missing row")
            }
            try await meter.measure(
                model.selected == nil ? "sidebar.fromDraft" : "sidebar.select",
                content: {
                    guard model.selected == thread.id, let current = model.current else { return false }
                    let entries = Set(current.entries.map(\.id))
                    return root.transcript.views.contains { key, view in
                        guard entries.contains(key.entry), let reply = view as? MarkdownReply else {
                            return false
                        }
                        return reply.pieces.contains {
                            !$0.visibleRect.isEmpty && !$0.isHiddenOrHasHiddenAncestor
                        }
                    }
                },
                {
                    guard row.accessibilityPerformPress() else { throw ReadingError.message("Inactive row") }
                },
                changed: {
                    model.selected == thread.id && model.project == thread.project
                        && sidebar.list.selectedID == .thread(thread.id) && !root.transcript.isHidden
                })
        }
        if i == 0, !fixture.sinks.isEmpty { try await observeStreaming() }
        try await reading()
        if i == 0 { try await continuousInput() }
        try await scrollSidebar()
        try await meter.nativeControls(sidebar, thread: fixture.movable)
        try await editSections(i)
        try await organize(i)
        try await dragThreads()
        try await archiveAndRestore()
        try await panels(i)
        try await meter.measure(
            "newThread",
            {
                let button = sidebar.newThread
                guard button.isEnabled, !button.isHiddenOrHasHiddenAncestor,
                    button.sendAction(button.action, to: button.target)
                else { throw ReadingError.message("New Thread button unavailable") }
            },
            changed: {
                model.selected == nil && !root.context.isHidden
            })
        try await pickers()
    }

    func reading() async throws {
        let editor = root.composer.editor
        let pending = editor.string + "a"
        try await meter.measure(
            "composer.type",
            {
                editor.insertText(
                    "a", replacementRange: NSRange(location: editor.string.utf16.count, length: 0))
            }, changed: { model.draft.text == pending && editor.string == pending })
        let scroll = root.transcript.scroll
        let before = scroll.documentVisibleRect.minY
        let by = before > 120 ? -88 : 88
        let event = try wheelEvent(by)
        try await meter.measure(
            "transcript.scroll", wheel: by, { scroll.scrollWheel(with: event) },
            changed: {
                scroll.documentVisibleRect.minY != before && root.transcript.mountedCount > 0
            })
    }

    func wheelEvent(_ by: Int) throws -> NSEvent {
        guard
            let wheel = CGEvent(
                scrollWheelEvent2Source: nil, units: .pixel, wheelCount: 1,
                wheel1: Int32(-by), wheel2: 0, wheel3: 0)
        else { throw ReadingError.message("Wheel unavailable") }
        wheel.setIntegerValueField(.scrollWheelEventIsContinuous, value: 1)
        wheel.setIntegerValueField(.scrollWheelEventPointDeltaAxis1, value: Int64(-by))
        guard let event = NSEvent(cgEvent: wheel) else {
            throw ReadingError.message("Wheel unavailable")
        }
        return event
    }

    func organize(_ i: Int) async throws {
        let group = SidebarGroup.custom(i.isMultiple(of: 2) ? fixture.section.id : fixture.inbox.id)
        for closed in [true, false] {
            try await meter.measure(
                closed ? "section.collapse" : "section.expand",
                {
                    sidebar.list.disclose(.group(group))
                }, changed: { sidebar.arrangement.collapsed.contains(group) == closed })
        }
        let thread = model.selected
        let project = model.project
        guard sidebar.arrangement.grouping == .none else {
            throw ReadingError.message("Unexpected group")
        }
        for mode in [SidebarGrouping.project, .host, .none] {
            let menu = sidebar.contextMenu(for: nil)
            guard let modes = menu.item(withTitle: "Grouping")?.submenu,
                let item = modes.item(withTitle: mode.rawValue)
            else { throw ReadingError.message("Missing grouping action") }
            try await meter.measure(
                "group." + mode.rawValue, { try invoke(item) },
                changed: {
                    sidebar.arrangement.grouping == mode
                        && sidebar.rows.contains {
                            $0.item == .group(.main) && $0.title == mode.heading
                        }
                })
            if mode != .none { try await disclose(mode) }
        }
        guard thread == model.selected && project == model.project else {
            throw ReadingError.message("Changed project or thread while grouping")
        }
        let id = fixture.movable
        let to = i.isMultiple(of: 2) ? fixture.inbox : fixture.section
        let menu = sidebar.contextMenu(for: .thread(id))
        guard let move = menu.item(withTitle: "Move to Section")?.submenu,
            let item = move.item(withTitle: to.name)
        else { throw ReadingError.message("Missing section action") }
        try await meter.measure(
            "section.move", { try invoke(item) },
            changed: {
                model.threads.first(where: { $0.id == id })?.sectionID == to.id
            })
        for pinned in [true, false] {
            let menu = sidebar.contextMenu(for: .thread(id))
            guard let item = menu.item(withTitle: pinned ? "Pin" : "Unpin") else {
                throw ReadingError.message("Missing pin action")
            }
            try await meter.measure(
                pinned ? "thread.pin" : "thread.unpin",
                {
                    try invoke(item)
                }, changed: { model.threads.first(where: { $0.id == id })?.pinned == pinned })
        }
    }

    // Dispatch like a menu selection. NSMenu.performActionForItem(at:)
    // adds a delay when called repeatedly by an automated test.
    func invoke(_ item: NSMenuItem) throws {
        guard item.isEnabled, let action = item.action, let target = item.target,
            NSApp.sendAction(action, to: target, from: item)
        else { throw ReadingError.message("Unavailable menu action: " + item.title) }
    }

    func panels(_ i: Int) async throws {
        let width: CGFloat = i.isMultiple(of: 2) ? 268 : 248
        try await meter.measure(
            "sidebar.resize", { root.divider.resize(width) }, changed: { root.motion.value.x == width })
        let target: CGFloat = i.isMultiple(of: 2) ? 1160 : 1180
        try await meter.measure(
            "window.resize",
            {
                host.setContentSize(CGSize(width: target, height: 800))
            }, changed: { root.bounds.width == target })
        for name in ["sidebar.hide", "sidebar.show", "inspector.show", "inspector.hide"] {
            let old = root.motion.value
            try await meter.measure(
                name,
                {
                    if name.hasPrefix("sidebar") { root.toggleSidebar() } else { root.toggleChanges() }
                }, changed: { root.motion.value != old })
            try await meter.settle { root.motion.value == root.motion.target }
            if name == "inspector.show" {
                guard let pane = root.changes else { throw ReadingError.message("Missing inspector") }
                let next: CGFloat = i.isMultiple(of: 2) ? 322 : 352
                try await meter.measure(
                    "inspector.resize", { pane.divider.resize(next) },
                    changed: { root.motion.value.y == next && pane.frame.width == next })
            }
        }
        try await meter.measure(
            "palette.open", { root.toggleCommands() }, changed: { !root.palette.isHidden })
        try await meter.measure(
            "palette.dismiss", { root.toggleCommands() }, changed: { root.palette.isHidden })
    }

    func pickers() async throws {
        let context = root.context
        for (name, box) in [
            ("project", context.project), ("host", context.host),
            ("access", root.composer.access), ("location", context.location),
        ] {
            guard !box.isHiddenOrHasHiddenAncestor, box.isEnabled,
                let candidate = box.options.first(where: { $0.id != box.selectedID })
            else {
                throw ReadingError.message("Unavailable picker " + name)
            }
            try await meter.measure(
                name + ".open", { box.sendAction(box.action, to: box.target) },
                changed: {
                    box.panel.window === host && box.isAccessibilityExpanded()
                        && !box.panel.isHiddenOrHasHiddenAncestor && !box.panel.visibleRect.isEmpty
                })
            if name == "project" {
                try await meter.measure(
                    "project.filter", { box.panel.query = candidate.title },
                    changed: {
                        box.panel.query == candidate.title
                    })
            }
            try await meter.measure(
                name + ".choose", { box.panel.onSelect(candidate.id) },
                changed: {
                    box.selectedID == candidate.id
                })
        }
    }
}
