import Foundation

extension CodexExample {
    private static func progress(_ value: String) -> Entry { Entry(.work(.progress(value))) }

    private static func batch(files: Int, commands: Int, searches: Bool = false) -> [Entry] {
        var calls = [ToolCall]()
        if searches {
            calls.append(ToolCall(.searchFiles("routeStyle"), detail: "Found 4 matches in MapView.swift."))
        }
        for i in 0..<files {
            let name = "Route-\(i + 1).json"
            calls.append(ToolCall(.read(name), detail: "Waypoint list and elevation samples from \(name)."))
        }
        for i in 0..<commands {
            let command = "swift run fieldbook check --frame \(i + 1) --format summary"
            calls.append(ToolCall(.command(command), detail: "\(command)\nFrame \(i + 1) passed."))
        }
        return calls.map { Entry(.work(.call($0))) }
    }

    static func studies(_ images: [ViewedImage]) -> Conversation {
        let notice = Entry(.status("Stopped"))
        var entries = [
            Entry(
                .prompt("Try a few different palettes for the trail guide."),
                turn: .init(outcome: .stopped(notice: notice.id), elapsed: 83383)),
            progress(
                "I found the brightest edge where the ridge meets the lake. I’m varying the sky and foreground colors to see which combinations keep the two ridges distinct."
            ),
        ]
        entries += batch(files: 3, commands: 28)
        entries.append(Entry(.work(.call(ToolCall(.images(images))))))
        entries.append(
            progress(
                "The [morning study](asset:ridge-0) has a softer reflection on the water. In the [evening study](asset:ridge-3), the sun is still competing with the far ridge."
            ))
        entries += batch(files: 7, commands: 67)
        entries.append(
            progress(
                "I compared the silhouettes across the full series. The foreground trees are easy to read in the larger prints, but a few disappear at thumbnail size."
            ))
        entries += batch(files: 12, commands: 67)
        entries.append(
            progress(
                "The [revised lake view](asset:ridge-7) separates the two shorelines. I’m checking how it looks on the smallest cover."
            ))
        entries += batch(files: 7, commands: 62)
        entries.append(
            progress("The new palette works at six cover sizes. I still have the two panoramic versions to check.")
        )
        entries.append(notice)
        return Conversation(project: "Fieldbook", title: "Trail guide covers", entries: entries)
    }

    static let files = [
        "MapView.swift":
            "import SwiftUI\n\nstruct MapView: View {\n    var route: Route\n\n    var body: some View {\n        Text(route.name)\n    }\n}",
        "Route.swift": "struct Route {\n    let name: String\n    let distance: Double\n}",
        "Palette.swift":
            "import SwiftUI\n\nenum Palette {\n    static let lake = Color.teal\n    static let trail = Color.orange\n}",
        "TrailTests.swift":
            "import Testing\n\n@Test func distance() {\n    let lake = Route(name: \"Alder\", distance: 3.2)\n    #expect(lake.distance > 0)\n}",
        "layout.sh": "swift test --filter TrailTests\nswift run fieldbook preview --width 360",
    ]

    static let mixed: [ToolCall] = {
        func command(_ value: String, _ result: String) -> ToolCall {
            ToolCall(.command(value), detail: value + "\n\n" + result)
        }
        return [
            command(
                "rg -n 'routeStyle|selection|mapRegion|previewWidth' Sources/Fieldbook/Features/TrailGuide/Views/RouteOverview",
                "Found the route style in MapView.swift."),
            ToolCall(.read("MapView.swift")),
            ToolCall(.read("Route.swift")),
            ToolCall(.read("Palette.swift")),
            ToolCall(.read("TrailTests.swift")),
            command("swift build --product fieldbook", "Build complete."),
            command("swift test --filter TrailTests", "4 tests passed."),
            command(
                "swift run fieldbook preview --width 360 --appearance light --route alder-loop",
                "Saved the compact preview."),
            command(
                "swift run fieldbook preview --width 720 --appearance light --route alder-loop",
                "Saved the regular preview."),
            command(
                "swift run fieldbook preview --width 720 --appearance dark --route alder-loop",
                "Saved the dark preview."),
            command("swift run fieldbook compare --appearance dark", "No unexpected changes."),
            command("swift run fieldbook audit --larger-text", "2 labels need more room."),
            command("swift run fieldbook measure --label trail-name", "172 points."),
            command("swift run fieldbook measure --label distance", "54 points."),
            ToolCall(.read("layout.sh")),
            command("swift run fieldbook check --all-routes", "All routes have names."),
            command("swift run fieldbook check --locale fr", "No labels overlap."),
            command("git diff --check", "No whitespace errors."),
            ToolCall(.integration("Fieldbook"), detail: "Opened the route overview using sample data."),
        ]
    }()

    static func live(_ images: [ViewedImage], seconds: Int) -> Conversation {
        var entries = [
            Entry(
                .prompt("Check the route labels at several window widths."),
                turn: .init(outcome: .running, elapsed: seconds)),
            progress(
                "The map changes on `main` passed the first build. I’m checking how the labels behave as you scroll and resize the window."
            ),
            Entry(
                .work(
                    .call(
                        ToolCall(
                            .read("MapView.swift"), title: "Checking route label placement",
                            detail: "Measuring the selected route in the preview.")))),
            progress(
                "The route overview now has three layouts. Each reserves space for the distance before it places the route name."
            ),
        ]
        entries += batch(files: 3, commands: 8)
        entries.append(
            progress(
                "The first 30 interface tests passed. I’m comparing the previews at narrow widths, including the dark appearance."
            ))
        entries += batch(files: 0, commands: 30, searches: true)
        entries.append(Entry(.work(.call(ToolCall(.images(images))))))
        entries.append(
            progress(
                "The route labels on `main` now wrap to whole lines. The narrow previews also show that the distance stays visible when the title is long."
            ))
        entries += mixed.map { Entry(.work(.call($0))) }
        entries.append(
            progress(
                "Fieldbook is open. I’ll try switching between routes and checking the keyboard shortcuts in the map window."
            ))
        entries.append(
            Entry(
                .work(
                    .call(
                        ToolCall(
                            .computer("Fieldbook"), title: "Testing route selection",
                            detail: "Checking focus and the selected route.")))))
        entries.append(Entry(.work(.compaction(.running))))
        return Conversation(project: "Fieldbook", title: "Review the map", entries: entries, phase: .streaming)
    }
}
