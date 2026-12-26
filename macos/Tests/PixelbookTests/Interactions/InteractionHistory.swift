import AppKit
import MisoMacUI

@testable import MisoClient
@testable import MisoLive
@testable import MisoSDK
@testable import Pixelbook

/// Real directory projection, read-only selection, caching and AppKit surface.
/// Only the records and arrival of a page are synthetic. No transport latency
/// or provider usage is included in the selection timings.
@MainActor
final class InteractionHistory {
    let browser = ConversationBrowser()
    static let folders = (0..<24).map { i in
        ConnectedState.Project(id: "p\(i)", name: "Project \(i)", path: "/Sample/Project \(i)")
    }
    static let catalog: WorkspaceCatalog = {
        let account = ConnectedState.Account(id: "demo", name: "Demo", provider: "Codex", subscription: true)
        var catalog = WorkspaceCatalog(accounts: [account], projects: folders, deviceID: "local")
        for folder in folders { catalog.projectBindings[folder.id] = "binding-" + folder.id }
        let entries = (0..<501).map { i in
            let folder = folders[i % folders.count]
            let id = "t\(i)"
            let title = "Review \(i)"
            let updated = UInt64(501 - i)
            catalog.history[id] = MisoAPI.ThreadRecord(
                threadID: id, projectID: folder.id, ownerID: "local", title: title,
                agent: "codex", accountID: account.id, model: nil, effort: nil,
                location: .init(kind: "local", base: nil), baseCommit: nil, access: "none",
                turnID: "turn7", status: "completed", updatedAt: updated,
                pinned: i < 2, archived: false, parent: nil, origin: nil, imported: nil, path: nil)
            return ConversationDirectory.Entry(
                id: id, ownerID: "local", host: "This Mac", projectID: folder.id, project: folder.name,
                accountID: account.id, provider: account.provider, canResume: true, title: title, archived: false,
                updatedAt: updated, working: false, waiting: false, worktree: false)
        }
        catalog.directory = ConversationDirectory(
            deviceID: "local", readerID: "test", grouping: .none, pinned: ["t0", "t1"], sections: [],
            entries: entries)
        return catalog
    }()

    func show(_ id: String) {
        guard let target = ConversationTarget(id, in: Self.catalog) else { return }
        _ = browser.begin(target)
    }

    private func page(_ target: ConversationTarget) -> ConversationBrowser.Cached {
        var turns = [MisoAPI.Turn]()
        var entries = [MisoAPI.Entry]()
        for i in 0..<8 {
            let turn = "turn\(i)"
            turns.append(
                .init(
                    threadID: target.id, ownerID: "local", turnID: turn, number: UInt64(i + 1),
                    startedAt: 1, finishedAt: 2, access: "none", status: "completed", error: nil))
            for role in ["user", "assistant"] {
                let text =
                    role == "user"
                    ? "Check \(i) in \(target.id)" : "Checked **\(target.entry.project)** in \(target.id)."
                entries.append(
                    .init(
                        threadID: target.id, ownerID: "local", turnID: turn,
                        entryID: role + turn, position: role == "user" ? 1 : 2,
                        kind: .message(role: role, text: text, phase: nil, attachments: [])))
            }
        }
        let transcript = FeedTranscript(
            sequence: 1, thread: target.row, turns: turns, entries: entries, question: nil, pending: [],
            before: nil)
        return .init(
            target: target, transcript: transcript, draft: .init(text: "Draft " + target.id), authorization: nil)
    }

    func round(_ root: Content, meter: InteractionMeter) async throws {
        let model = root.model
        let list = root.sidebar.list
        guard model.threads.count == Self.catalog.history.count else {
            throw ReadingError.message("Connected sidebar dropped conversations")
        }
        browser.cancel(clear: true)
        for key in ["t0", "t1"] {
            guard let target = ConversationTarget(key, in: Self.catalog) else {
                throw ReadingError.message("Missing authorized conversation")
            }
            browser.remember(page(target))
        }

        func pick(_ key: String, _ name: String, cached: Bool) async throws {
            guard let thread = model.threads.first(where: { $0.directoryEntry?.id == key }),
                let row = list.row(for: .thread(thread.id)), !row.visibleRect.isEmpty
            else {
                throw ReadingError.message("Missing connected sidebar row " + key)
            }
            try await meter.measure(
                name,
                {
                    guard row.accessibilityPerformPress() else { throw ReadingError.message("Cannot navigate") }
                },
                changed: {
                    model.selected == thread.id && list.selectedID == .thread(thread.id)
                        && model.current?.entries.count == (cached ? 16 : 0)
                        && model.project == thread.project && root.context.isHidden
                        && root.composer.editor.string == (cached ? "Draft " + key : "")
                        && !root.composer.editor.isEditable
                        && (cached ? root.transcript.mountedCount > 0 : root.transcript.mountedCount == 0)
                })
        }

        try await pick("t0", "connected.fromDraft", cached: true)
        try await pick("t1", "connected.cached", cached: true)
        guard
            let up = NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: [.function, .numericPad],
                timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: root.window?.windowNumber ?? 0,
                context: nil, characters: "\u{F700}", charactersIgnoringModifiers: "\u{F700}", isARepeat: false,
                keyCode: 126)
        else { throw ReadingError.message("Cannot create arrow key event") }
        try await meter.measure(
            "connected.keyboard", { list.keyDown(with: up) },
            changed: {
                model.current?.directoryEntry?.id == "t0" && root.composer.editor.string == "Draft t0"
                    && root.window?.firstResponder === list
            })
        try await pick("t2", "connected.cold", cached: false)
        guard let stale = browser.selection, stale.cached == nil, model.connection?.state.notice != nil else {
            throw ReadingError.message("Missing loading state")
        }
        try await pick("t0", "connected.revisit", cached: true)
        browser.fail(stale, ServiceFailure.changed)
        guard browser.selection?.target.id == "t0", model.current?.entries.count == 16,
            root.composer.editor.string == "Draft t0"
        else {
            throw ReadingError.message("Late read replaced a newer selection")
        }
        try await pick("t3", "connected.cold", cached: false)
        guard let active = browser.selection else { throw ReadingError.message("Selection vanished") }
        let result = page(active.target)
        try await meter.measure(
            "connected.page",
            {
                browser.remember(result)
                active.cached = result
                active.reading = false
                browser.changed()
            },
            changed: {
                model.current?.entries.count == 16 && root.transcript.mountedCount > 0
                    && root.composer.editor.string == "Draft t3"
            })
        try await meter.measure(
            "connected.newThread",
            {
                let button = root.sidebar.newThread
                guard button.sendAction(button.action, to: button.target) else {
                    throw ReadingError.message("Cannot start connected draft")
                }
            },
            changed: {
                model.selected == nil && !root.context.isHidden && root.composer.editor.string.isEmpty
                    && !model.hasProject && root.composer.editor.isEditable
            })
    }
}
