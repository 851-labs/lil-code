import AppKit
import LilCodeClient
import LilCodeUI

// This switch deliberately has no default. A new transcript block needs a
// dedicated example, even when no sample conversation happens to contain one.
extension Block {
    var exampleID: String {
        switch self {
        case .prompt: "prompt"
        case .reply: "reply"
        case .code: "code"
        case .activity: "activity"
        case .work: "transcript"
        case .status: "status"
        }
    }
}

extension ComponentStory {
    static let playback = ComponentStory(
        "playback", "Playback", "play.rectangle",
        "Select a passage, follow a streaming reply or scroll a long history.",
        variants: ["Conversation", "Streaming", "Long history"],
        build: buildTranscript)

    private static func buildTranscript(_ variant: Int) -> ComponentExample {
        let view = Transcript()
        var thread = MockClient().history[0]
        let example = ComponentExample(view, widths: 340...860, resettable: true) { _, height in max(280, height) }
        switch variant {
        case 1:
            thread.entries = [
                Entry(
                    .prompt("How do we preserve the reading position?"),
                    turn: .init(outcome: .running, started: Date())), Entry(.reply("")),
            ]
            thread.phase = .streaming
            let reply =
                "Remember the first visible message and its distance from the top of the window. When the sidebar opens, remeasure the visible messages and restore that distance. Keep following new replies if the reader is at the bottom."
            example.onFirstDisplay = { [weak view, weak example, thread] in
                let task = Task { @MainActor [weak view, weak example] in
                    var current = thread
                    var text = ""
                    for word in reply.split(separator: " ") {
                        try? await Task.sleep(for: .milliseconds(135))
                        guard !Task.isCancelled, let view else { return }
                        text += (text.isEmpty ? "" : " ") + word
                        current.entries[1].block = .reply(text)
                        view.show(current)
                    }
                    current.finishTurn(.completed)
                    current.phase = .idle
                    view?.show(current)
                    example?.didChange("Stream finished")
                }
                example?.stop = { task.cancel() }
            }
        case 2:
            thread.entries = (1...100).flatMap { n in
                [
                    Entry(.prompt("Check the results of run \(n).")),
                    Entry(
                        .activity(
                            summary: "Ran 14 tests", detail: "SidebarTests · 8 passed\nComposerTests · 6 passed")),
                    Entry(.reply("Run \(n) finished. The editor retained focus through each change of project.")),
                ]
            }
        default: break
        }
        view.show(thread)
        return example
    }

    private static func block(
        _ title: String, _ icon: String, _ help: String,
        _ choices: [(String, Block)], expanded: Set<Int> = []
    ) -> ComponentStory {
        let key = choices[0].1.exampleID
        precondition(choices.allSatisfy { $0.1.exampleID == key })
        return ComponentStory(key, title, icon, help, variants: choices.map(\.0)) { index in
            let row = BlockRow()
            let block = choices[index].1
            var open = expanded.contains(index)
            let resettable = if case .activity = block { true } else { false }
            let example = ComponentExample(row, widths: 256...760, resettable: resettable) { width, _ in
                row.arrange(width: width)
            }
            row.toggle = { [weak row, weak example] in
                open.toggle()
                row?.show(block, expanded: open)
                example?.needsMeasurement()
                example?.didChange(open ? "Expanded" : "Collapsed")
            }
            row.toggleWrap = { [weak row, weak example] in
                guard let row else { return }
                row.setWrapped(!row.wrapped)
                example?.needsMeasurement()
            }
            row.show(block, expanded: open)
            return example
        }
    }

    static let transcriptBlocks: [ComponentStory] = [
        block(
            "User Message", "person.bubble", "Check the bubble width, line breaks and text selection.",
            [
                ("Short", .prompt("Can we keep the sidebar open?")),
                (
                    "Long",
                    .prompt(
                        "Preserve the draft when I switch projects. Keep the cursor in the same place when I return, even if the composer has changed width."
                    )
                ),
                (
                    "Multilingual",
                    .prompt(
                        "Can we test these labels?\n日本語 · 新しい会話\nالعربية · محادثة جديدة\nRomână · Conversație nouă"
                    )
                ),
            ]),
        block(
            "Assistant Message", "text.alignleft",
            "Select a passage, then resize the window to see how the text wraps.",
            [
                ("Short", .reply("The selected thread stays open when the sidebar closes.")),
                (
                    "Paragraphs",
                    .reply(
                        "I found two paths that change the active thread. Only one of them restores the selection.\n\nI’ll move the selection into the draft and add a test that switches projects between two edits."
                    )
                ),
                (
                    "Long path",
                    .reply(
                        "Look inside Sources/Pixelbook/Components/Transcript/Accessibility/TranscriptActivityRowTests.swift for the keyboard test."
                    )
                ),
            ]),
        block(
            "Code Block", "chevron.left.forwardslash.chevron.right",
            "Select a range or copy the complete snippet.",
            [
                ("Swift", .code(file: "ThreadList.swift", source: MockClient.snippet)),
                (
                    "Shell",
                    .code(
                        file: "Build.sh",
                        source: "swift build --product lil-code\nswift test --filter NavigationTests")
                ),
                (
                    "Python",
                    .code(
                        file: "greeting.py",
                        source:
                            "def greet(name: str) -> str:\n    # Keep the original spelling\n    return f\"Hello, {name}! 🌊\"\n\nprint(greet(\"東京\"))"
                    )
                ),
                (
                    "Long lines",
                    .code(
                        file: "Selection.swift",
                        source:
                            "let highlights = model.threads.filter { thread in thread.project == activeProject && (thread.pinned || thread.unread || !thread.draft.text.isEmpty) }"
                    )
                ),
            ]),
        block(
            "Tool Activity", "wrench.and.screwdriver", "Click the summary to expand or collapse the output.",
            [
                (
                    "Collapsed",
                    .activity(summary: "Read 3 files", detail: "Sidebar.swift\nComposer.swift\nConversation.swift")
                ),
                (
                    "Expanded",
                    .activity(
                        summary: "Ran 14 tests",
                        detail: "Test Suite ‘NavigationTests’ passed.\nExecuted 14 tests, with 0 failures.")
                ),
                (
                    "Long output",
                    .activity(
                        summary: "Found 60 matches",
                        detail: (1...60).map { "Sources/Example\($0).swift    \($0 * 4) matches" }.joined(
                            separator: "\n"))
                ),
            ], expanded: [1, 2]),
        block(
            "Status", "info.circle", "Compare short notices with a longer status message.",
            [
                ("Stopped", .status("Stopped")),
                ("Approved", .status("Approved once")),
                ("Declined", .status("Declined. The project files are unchanged.")),
            ]),
    ]
}
