import Dependencies
import Foundation

package struct MockClient: ConversationSamples {
    @Dependency(\.continuousClock) private var clock
    private let delay = Duration.milliseconds(145)

    package init() {}

    package let accounts = [
        Account(id: "work", name: "Work", provider: "Codex", models: ["Standard", "Fast"], connected: [.mac]),
        Account(
            id: "personal", name: "Personal", provider: "Claude", models: ["Balanced", "Quick"],
            connected: [.mac, .mini]),
        Account(
            id: "studio", name: "Studio", provider: "Codex", models: ["Standard", "Fast"], connected: [.mini]),
    ]
    package let projects = ["lil-code", "lil-mux", "atlas", "inkwell", "website"]
    package func branches(in project: String) -> [String] {
        let shared = ["main", "release", "fix/keyboard-focus"]
        switch project {
        case "lil-code":
            return shared + [
                "feature/sidebar-sections", "feature/inline-review", "feature/searchable-pickers",
                "fix/editor-selection", "fix/window-restoration", "test/streaming-replay",
            ]
        case "lil-mux": return shared + ["feature/terminal-presets", "fix/split-panes"]
        default: return shared
        }
    }

    package static let review = Approval(action: "Update Tests/SidebarTests.swift", folder: "~/Projects/lil-code")
    package static let snippet = """
        func orderedThreads(_ threads: [Thread]) -> [Thread] {
            let pinned = threads.filter(\\.pinned)
            let other = threads.filter { !$0.pinned }

            return pinned + other
        }
        """

    package var history: [Conversation] {
        [
            Conversation(
                project: "lil-code", title: "Keep pinned threads first", age: "8m", pinned: true,
                entries: [
                    Entry(
                        .prompt("Can we put pinned threads first and keep the rest in their original order?"),
                        turn: .init(outcome: .completed, elapsed: 12)),
                    Entry(
                        .work(
                            .progress(
                                "I’ll check how the sidebar orders threads and where it reads each thread’s pinned state."
                            ))),
                    Entry(
                        .work(
                            .call(
                                ToolCall(
                                    .read("SidebarView.swift"),
                                    detail: "The sidebar displays threads in the order provided.")))),
                    Entry(
                        .work(
                            .call(
                                ToolCall(.read("ThreadList.swift"), detail: "Each thread carries a pinned flag.")))
                    ),
                    Entry(
                        .reply(
                            "Split the list into two groups and join them with the **pinned threads first**. Swift preserves the order within each group."
                        )),
                    Entry(.code(file: "ThreadList.swift", source: Self.snippet)),
                    Entry(
                        .reply(
                            "For example, pinning the second and fourth threads puts them at the top in that order. Unpin both and the sidebar returns to its original order."
                        )),
                ], changes: [Self.pinnedPatch, Self.existing]),
            Conversation(
                project: "lil-mux", title: "Restore split panes", age: "1h", pinned: true,
                entries: [
                    Entry(.prompt("Which state do we need to save for split panes?")),
                    Entry(
                        .reply(
                            "Save the split direction, the ratio and the IDs of both children. Restore the focused pane after the tree has been rebuilt."
                        )),
                ]),
            Conversation(
                project: "lil-code", title: "Cover sidebar shortcuts", age: "4m",
                entries: [
                    Entry(.prompt("Add a regression test for the new thread shortcut.")),
                    Entry(
                        .work(
                            .call(
                                ToolCall(
                                    .read("SidebarTests.swift"), detail: "Found 6 tests for keyboard navigation."))
                        )),
                    Entry(
                        .work(
                            .progress(
                                "The existing tests cover switching between threads. I’ll add a case that presses \(Shortcut.newThread.hint) and checks that the previous draft survives."
                            ))),
                ], phase: .waiting(Self.review), changes: [Self.existing]),
            sample(
                0, "Simplify the composer", "26m",
                "Keep the text view mounted while switching between compact and expanded layouts."),
            sample(
                0, "Review keyboard focus", "2h",
                "After selecting a conversation, return focus to its editor and restore the saved selection."),
            sample(
                1, "Measure launch time", "3h",
                "Measure from process start to the first painted frame, then record when the terminal accepts input.",
                unread: true),
            sample(
                1, "Terminal color presets", "5h",
                "Use the system palette by default. Keep custom colors local to each preset.", remote: true),
            Conversation(
                project: "lil-mux", title: "Window restoration", age: "1d",
                entries: [Entry(.prompt("Check the saved window bounds before restoring."))],
                phase: .failed("The run was interrupted."),
                submitted: Draft(text: "Check the saved window bounds before restoring.")),
            sample(2, "Improve map labels", "1d", "Hide labels that overlap a higher priority landmark."),
            sample(
                2, "Offline tile cache", "2d",
                "Evict the least recently used tiles first and keep the current region in memory.", remote: true),
            sample(3, "Markdown export", "2d", "Preserve the authored heading levels during export."),
            sample(4, "Release notes", "3d", "Lead with the new shortcuts and include a short example for each."),
            sample(4, "Update the changelog", "4d", "Group fixes by release date."),
            sample(0, "Window shortcuts", "6d", "Added shortcuts to the Window menu.", archived: true),
            sample(1, "Split pane focus", "8d", "Restore focus to the most recently used pane.", archived: true),
        ]
    }

    private func sample(
        _ index: Int, _ title: String, _ age: String, _ reply: String, unread: Bool = false,
        remote: Bool = false, archived: Bool = false
    ) -> Conversation {
        var draft = Draft()
        if remote {
            draft.identity = Identity(accountID: "personal", provider: "Claude", host: .mini, model: "Balanced")
        }
        return Conversation(
            project: projects[index], title: title, age: age, archived: archived, draft: draft,
            entries: [Entry(.prompt(title)), Entry(.reply(reply))], unread: unread)
    }

    package func run(_ turn: Turn) -> AsyncStream<Event> {
        let delay = turn.input.identity.model == "Fast" || turn.input.identity.model == "Quick" ? delay / 2 : delay
        return AsyncStream { continuation in
            let task = Task { [clock] in
                defer { continuation.finish() }
                func stream(_ text: String) async throws {
                    for (index, word) in text.split(separator: " ").enumerated() {
                        try await clock.sleep(for: delay)
                        continuation.yield(.delta((index == 0 && !text.hasPrefix(" ") ? "" : " ") + word))
                    }
                }
                do {
                    if let (request, allowed) = turn.decision {
                        if allowed {
                            continuation.yield(.change(Self.approvedPatch(request)))
                            try await stream(
                                "The approved edit is ready to review in Changes. No files were written.")
                        } else {
                            try await stream("I skipped the proposed edit. The project is unchanged.")
                        }
                        return
                    }
                    let codex = turn.input.identity.provider == "Codex"
                    if codex {
                        continuation.yield(
                            .work(
                                UUID(),
                                .call(ToolCall(.read("README.md"), detail: "Project overview for \(turn.project)"))
                            ))
                        try await clock.sleep(for: delay)
                        continuation.yield(
                            .work(
                                UUID(),
                                .call(
                                    ToolCall(
                                        .read("Tests/ExampleTests.swift"),
                                        detail: "The sample suite includes two smoke tests."))))
                    } else {
                        continuation.yield(
                            .append(
                                .activity(
                                    summary: "Reviewed project outline",
                                    detail: "Sample files in \(turn.project)\nREADME.md\nTests/ExampleTests.swift")
                            ))
                    }
                    let subject = turn.input.text.split(whereSeparator: { $0.isWhitespace }).prefix(8).joined(
                        separator: " ")
                    let proposal =
                        "For “\(subject)”, I’d start with a regression test in \(turn.project). The test should capture the expected behavior before changing the implementation."
                    if codex && turn.input.access == .ask {
                        continuation.yield(.work(UUID(), .progress(proposal)))
                        try await clock.sleep(for: delay * 5)
                    } else {
                        try await stream(proposal)
                    }
                    if turn.input.access == .ask {
                        let folder =
                            turn.input.location == .local
                            ? "~/Projects/\(turn.project)" : "~/Worktrees/\(turn.project)-demo"
                        continuation.yield(
                            .request(Approval(action: "Add a test to Tests/ExampleTests.swift", folder: folder)))
                    } else {
                        try await stream(" Read-only mode is on, so I’ll leave the test as a suggestion.")
                    }
                } catch { return }
            }
            continuation.onTermination = { _ in task.cancel() }
        }
    }
}
