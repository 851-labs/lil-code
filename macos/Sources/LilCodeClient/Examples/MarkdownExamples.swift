import AppKit
import LilCodeUI

extension ComponentStory {
    package static let markdown = ComponentStory(
        "markdown", "Markdown", "text.alignleft",
        "Compare the source with the same text in a reply. Select either side to copy it. Links stay inside Pixelbook.",
        variants: MarkdownSample.all.map(\.title),
        keywords: ["md", "formatting", "subheading", "checklist", "horizontal rule", "fences"]
    ) { index in
        let sample = MarkdownSample.all[index]
        return ReplyExample.make(sample.source, comparing: true)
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
            within a paragraph.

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
            | Stop   | Time  | Miles |
            | ------ | ----- | ----- |
            | Bridge | 07:10 | 1.4   |
            | Meadow | 08:20 | 3.2   |
            | Mill   | 09:00 | 4.5   |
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
}

/// Render directly through the message view, including its normal code
/// controls. Only the example handles link activation and wrapping state.
@MainActor package enum ReplyExample {
    package static func make(_ source: String, comparing: Bool = false) -> ComponentExample {
        let reply = MarkdownReply()
        let assets = TranscriptAssets(
            images: ["map": { NSImage(systemSymbolName: "map", accessibilityDescription: "Trail map") }],
            files: ["notes": "Field notes"])
        var wraps = Set<Int>()
        reply.show(source, assets: assets, wraps: wraps)
        reply.setAccessibilityLabel("Rendered reply")
        let example: ComponentExample
        if comparing {
            let pair = MarkdownComparison(source: source, reply: reply)
            example = ComponentExample(pair, widths: 280...ComponentExample.columnWidth) { width, _ in
                pair.arrange(width: width)
            }
        } else {
            example = ComponentExample(reply, widths: 280...ComponentExample.columnWidth) { width, _ in
                reply.arrange(width: width)
            }
        }
        example.hasResettableState = reply.pieces.contains { $0 is BlockRow }
        reply.wrap = { [weak reply, weak example] index in
            if !wraps.insert(index).inserted { wraps.remove(index) }
            reply?.show(source, assets: assets, wraps: wraps)
            example?.needsMeasurement()
        }
        reply.resized = { [weak example] in example?.needsMeasurement() }
        reply.open = { [weak example] value, _ in
            switch assets.destination(value) {
            case .web(let url): example?.didChange(url.absoluteString)
            case .file: example?.didChange("Notes.md")
            case .image: example?.didChange("Trail map")
            case nil: break
            }
        }
        return example
    }
}

final class MarkdownComparison: Surface {
    let markup = Reading()
    let reply: MarkdownReply
    private let divider = NSBox()

    init(source: String, reply: MarkdownReply) {
        self.reply = reply
        super.init()
        markup.setAccessibilityLabel("Markdown source")
        markup.display(Typeset.text(source, mono: true, color: .secondaryLabelColor))
        divider.boxType = .separator
        add(markup, divider, reply)
    }
    required init?(coder: NSCoder) { nil }

    func arrange(width: CGFloat) -> CGFloat {
        let stacked = width < 640
        let leading = stacked ? width : floor((width - 40) / 2)
        let trailing = stacked ? width : width - leading - 40
        let h = markup.measure(width: leading)
        let rendered = reply.arrange(width: trailing)
        markup.place(0, 0, leading, h)
        if stacked {
            divider.place(0, h + 12, width, 1)
            reply.place(0, h + 25, trailing, rendered)
            return h + 25 + rendered
        }
        let height = max(h, rendered)
        divider.place(leading + 19, 0, 1, height)
        reply.place(leading + 40, 0, trailing, rendered)
        return height
    }
}
