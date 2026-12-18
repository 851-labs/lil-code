import AppKit
import LilCode

let args = Array(CommandLine.arguments.dropFirst())
let app = NSApplication.shared
if args.first == "--benchmark" {
    do {
        try BenchmarkRun.run(args)
    } catch {
        let message = (error as? BenchmarkError)?.rawValue ?? error.localizedDescription
        FileHandle.standardError.write(Data((message + "\n").utf8))
        exit(1)
    }
} else if args.contains("--help") || args.contains("-h") {
    print(
        """
        Usage: lil-code-playground [component]
               lil-code-playground --list
               lil-code-playground --review [component …]
               lil-code-playground --benchmark report.json [--agents 1|5|500] [--duration 60...240] [--warmup 3...30] [--no-cache] [--smoke]

        Open an example by ID, or run without an argument to start with Transcript.
        Use \(Shortcut.find.hint) to find examples, \(Shortcut.resetExample.hint) to reset the example, and \(Shortcut.fit.hint) to fit the preview.
        --list shows the available IDs and variants.
        --review renders the requested components offscreen in .build/playground-review/.
        Open transcript-stress to scroll a live reply, inspect nested tools or type in the composer.
        --benchmark needs the bundled app. It opens a visible click-through panel on the fastest display.
        By default it measures 60 seconds after a 5-second warm-up. --smoke runs a brief functional check.
        """
    )
} else if args.contains("--list") {
    for story in Catalog.all { print("\(story.id)\t\(story.title)\t\(story.variants.joined(separator: ", "))") }
} else if args.contains("--review") {
    app.setActivationPolicy(.prohibited)
    try GalleryReview.render(ids: args.filter { $0 != "--review" }.map(Catalog.componentID))
} else {
    let start = args.first.flatMap { id in Catalog.all.first { $0.id == Catalog.componentID(id) } } ?? .transcript
    app.setActivationPolicy(.regular)
    let delegate = PlaygroundApp(start: start)
    app.delegate = delegate
    withExtendedLifetime(delegate) { app.run() }
}
