import AppKit
import LilCodeClient
import LilCodeUI

extension ComponentStory {
    static let markdown = ComponentStory(
        "markdown", "Markdown", "text.alignleft",
        "Compare each reply with the Markdown below it. Select text to copy it or click a link to open it.",
        variants: MarkdownSample.all.map(\.title),
        keywords: ["md", "formatting", "subheading", "checklist", "horizontal rule", "fences"]
    ) { index in
        MarkdownSample.all[index].example()
    }
}

struct MarkdownSample {
    let title: String
    let source: String

    init(_ title: String, _ source: String) {
        self.title = title
        self.source = source
    }

    static let all: [Self] = [
        .init(
            "Headings",
            """
            # Field notes

            ## A walk by the river

            ### Along the bank

            #### Tracks in the mud

            ##### Birds and insects

            ###### Further reading
            """),
        .init(
            "Paragraphs and line breaks",
            """
            Wrapped lines join
            within a paragraph. By the time we reached the river, the first light
            had caught the top of the trees. A heron stood still in the shallows
            while the rest of the flock flew upstream.

            At the footbridge\\
            just after sunrise.
            """),
        .init(
            "Inline styles",
            """
            *Emphasis*, **strong**, ***both***.

            ~~East~~ West along `river.path`.
            """),
        .init(
            "Bullet list",
            """
            - Water bottle
            - Pocket notebook
            - Binoculars
            """),
        .init(
            "Numbered list",
            """
            3. Cross the bridge.
            4. Follow the lower path.
            5. Turn left at the oak.
            """),
        .init(
            "Nested lists",
            """
            1. Pack a bag
               - Lunch
                 - Apples
                 - Rye bread
               - Raincoat
            2. Meet at the station
            """),
        .init(
            "Task list",
            """
            - [x] Download the map
            - [x] Check the forecast
            - [ ] Charge the camera
            """),
        .init(
            "Block quotes",
            """
            > The stream was perfectly still.
            >
            > > Even the reeds were quiet.
            """),
        .init(
            "Tables",
            """
            | Stop                  | Time  | Miles |
            | :-------------------- | :---: | ----: |
            | Bridge                | 07:10 | 1.4   |
            | Wildflower meadow     | 08:20 | 3.2   |
            | Mill                  | 09:00 | 4.5   |

            | Landmark | Location | What to look for |
            | --- | --- | --- |
            | Observation deck | Beside the pond | Ducks feeding near the edge of the water |
            | Footbridge | West path | Herons in the shallows |
            | Old mill | End of the trail | Swallows nesting under the eaves |
            """),
        .init(
            "Thematic break",
            """
            Outbound journey

            ---

            Return journey
            """),
        .init(
            "Links and attachments",
            """
            [Route guide](https://example.org)

            [Notes.md](document:notes) and
            [Trail map](asset:map)
            """),
        .init(
            "Reference links and automatic links",
            """
            Consult the [index][guide].

            [guide]: https://example.org/guide

            https://example.org/river
            """),
        .init(
            "Images and alternative text",
            """
            ![A heron in the reeds](heron.jpg)
            """),
        .init(
            "Escapes and literal HTML",
            #"""
            \*Star\* &amp; \_underscore\_

            <em>Plain text</em>
            """#),
        .init(
            "Fenced code",
            """
            ```swift
            let miles = [1.4, 3.2, 4.5]
            let stops = miles.count
            ```
            """),
        .init(
            "Indented code",
            """
                Trail/
                  Route.swift
                  Notes.md
            """),
    ]

    @MainActor func example() -> ComponentExample {
        let reply = MarkdownReply()
        let assets = TranscriptAssets(
            images: ["map": { NSImage(systemSymbolName: "map", accessibilityDescription: "Trail map") }],
            files: ["notes": "Field notes\n\nFollow the lower path from the footbridge to the old mill."])
        var wraps = Set<Int>()
        reply.show(source, assets: assets, wraps: wraps)
        reply.setAccessibilityLabel("Rendered reply")
        let example = ComponentExample(reply) { width, _ in reply.arrange(width: width) }
        example.source = ExampleSource(source, language: .markdown, isCollapsible: false)
        reply.wrap = { [weak reply, weak example] index in
            if !wraps.insert(index).inserted { wraps.remove(index) }
            reply?.show(source, assets: assets, wraps: wraps)
            example?.needsMeasurement()
        }
        reply.resized = { [weak example] in example?.needsMeasurement() }
        reply.open = assets.open
        return example
    }
}
