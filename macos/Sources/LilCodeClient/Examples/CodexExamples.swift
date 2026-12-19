import AppKit

extension ComponentStory {
    package static let transcript = ComponentStory(
        "transcript", "Transcript", "text.bubble",
        "Explore a Codex conversation with local sample data. Use Jump to state to compare the seven examples, or scroll through them in order.",
        variants: CodexExample.allCases.map(\.title),
        keywords: ["Codex", "Worked for", "web searches", "context compaction", "image strip", "tool calls"],
        build: { CodexExample.allCases[$0].make() })
}

/// The first four examples share a conversation, and the last two share a
/// running turn. Only presentation choices, scroll position and elapsed time vary.
@MainActor
enum CodexExample: CaseIterable {
    case finished, workOpen, searchesOpen, richAnswer, stopped, working, mixedCalls

    var title: String {
        switch self {
        case .finished: "Completed"
        case .workOpen: "Work open"
        case .searchesOpen: "Searches open"
        case .richAnswer: "Rich answer"
        case .stopped: "Stopped"
        case .working: "Working"
        case .mixedCalls: "Mixed calls"
        }
    }

    var note: String {
        switch self {
        case .finished: "Open Worked for 45s to see what happened before the answer."
        case .workOpen: "Expand the search summary. The answer stays below the work."
        case .searchesOpen: "Open a query to inspect its result, then close and reopen the work section."
        case .richAnswer:
            "Copy the route diagram or toggle line wrapping. Scroll up to open the linked trail notes."
        case .stopped: "Browse 48 route studies. Open a thumbnail, then press Escape to come back."
        case .working: "Inspect the latest progress and context marker. The clock is paused at 17m 18s."
        case .mixedCalls: "Open a file or a command. The image strip above stays independent."
        }
    }

    func make() -> ComponentExample {
        let view = Transcript()
        let example = ComponentExample(view, widths: 320...860) { _, height in max(300, height) }
        example.note = note
        let chat: Conversation
        switch self {
        case .finished, .workOpen, .searchesOpen, .richAnswer:
            chat = Self.walk
            view.assets.files = Self.trailNotes
        case .stopped:
            let photos = SampleImages.landscapes
            view.assets = SampleImages.assets(for: photos)
            chat = Self.studies(photos)
        case .working, .mixedCalls:
            let photos = SampleImages.windows
            view.assets = SampleImages.assets(for: photos)
            view.assets.files = Self.files
            chat = Self.live(photos, seconds: self == .working ? 1038 : 1045)
        }
        view.show(chat)
        var choices = TranscriptChoices()
        let nodes = view.plan.nodes
        let work = nodes.first { $0.id.part == .work }
        let images = nodes.first { $0.initiallyOpen }
        var start = nodes.first?.id
        if let work, self == .workOpen || self == .searchesOpen {
            choices.reduce(.expand(work.id, true))
            if self == .searchesOpen, let group = work.children.first(where: { $0.id.part == .group }) {
                choices.reduce(.expand(group.id, true))
                start = work.id
            }
        }
        switch self {
        case .working, .richAnswer: start = nil
        case .stopped: start = nodes.dropFirst().first?.id
        case .mixedCalls:
            start = images?.id
            if let group = nodes.first(where: { $0.children.count == Self.mixed.count }) {
                choices.reduce(.expand(group.id, true))
            }
        default: break
        }
        view.start(choices, at: start)
        return example
    }

    private static let trailNotes = [
        "Alder-Loop.txt": """
        Alder Loop
        Distance     3.2 km
        Ascent       45 m
        Surface      Packed gravel and boardwalk
        Stop         South Gate

        Follow the blue posts along the water. The first bench
        faces the lake just before the boathouse.
        """,
        "Orchard-Path.txt": """
        Orchard Path
        Distance     2.6 km
        Ascent       20 m
        Surface      Paved
        Stop         Mill Road

        Cross the little stone bridge at the end of the orchard.
        The café is on the square opposite the bus stop.
        """,
    ]

    private static let queries: [(String, String)] = [
        (
            "short lakeside walks near a bus stop with a café on the way back",
            "Two loops return to a café before noon."
        ),
        ("Alder Loop distance and elevation profile South Gate", "3.2 km with a gentle climb of 45 m."),
        ("Alder Loop path surface after rain", "The boardwalk bypasses the muddy shoreline."),
        ("Saturday morning bus timetable to South Gate", "The first two departures are at 08:20 and 08:50."),
        ("boathouse café Saturday opening hours", "Opens at 09:00 on Saturdays."),
        ("Orchard Path Mill Road circular walk map", "A paved 2.6 km circuit, beginning and ending at Mill Road."),
        (
            "quiet route from Mill Road bus stop to the lake via the old orchard avoiding the steep staircase at North Pier",
            "The orchard spur avoids the steps."
        ),
        ("trail closures and maintenance this weekend", "The north staircase is closed for repairs."),
        ("Alder Loop viewpoints morning light", "The east bank gets the earliest sun."),
    ]

    private static let walk: Conversation = {
        var entries = [
            Entry(
                .prompt(
                    "Can you help me pick a short walk for Saturday? I’d like to be by the water for an hour or so and stop for coffee on my way home. I’m taking the bus, so a loop would make things easier. I’d also like to avoid any steep steps, especially if it rains overnight."
                ), turn: .init(outcome: .completed, elapsed: 45)),
            Entry(
                .work(
                    .progress(
                        "I’ll compare the two lakeside paths, check the Saturday buses and look for a coffee stop close to the end of each walk."
                    ))),
        ]
        for (query, result) in queries {
            entries.append(Entry(.work(.call(ToolCall(.searchWeb(query), detail: query + "\n\n" + result)))))
        }
        entries.append(
            Entry(
                .reply(
                    """
                    I’d take the **Alder Loop**. It follows the water almost the whole way and brings you back to the same bus stop. You can have coffee on the terrace while you wait.

                    Both walks avoid the stairs at North Pier.

                    ### 1. [Alder Loop — 3.2 km](document:Alder-Loop.txt) ⭐ **My pick**

                    - About 50 minutes at a relaxed pace.
                    - A gentle climb of 45 metres.
                    - A boardwalk through the wettest stretch.
                    - Benches facing the lake just before the boathouse.
                    - Coffee from 9 am.
                    - A bus back every half hour.

                    [View the route notes](document:Alder-Loop.txt)

                    ### 2. [Orchard Path — 2.6 km](document:Orchard-Path.txt)

                    - About 40 minutes on foot.
                    - Paved all the way around.
                    - One short stretch by the lake.
                    - A bakery opposite the Mill Road stop.

                    ### Where to turn

                    ```
                              Lake
                                │
                      ┌─────────┴─────────┐
                      │     Boardwalk     │
                      │                   │
                     East                West
                     bank                bank
                      │                   │
                      └─────┐       ┌─────┘
                            │       │
                        South Gate  Café
                            │
                         Bus stop
                    ```

                    From South Gate, bear left toward the east bank. You’ll reach the boardwalk while the path is still quiet and finish at the café.

                    **If it rains, take Orchard Path.** The paved circuit drains quickly and the bakery has indoor seating.
                    """)))
        return Conversation(project: "Fieldbook", title: "Pick a lakeside walk", entries: entries)
    }()
}
