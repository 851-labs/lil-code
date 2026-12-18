import AppKit
import LilCode

let args = Array(CommandLine.arguments.dropFirst())
let app = NSApplication.shared
if args.contains("--help") || args.contains("-h") {
    print(
        """
        Usage: lil-code-playground [component]
               lil-code-playground --list
               lil-code-playground --review [component …]

        Open an example by ID, or run without an argument to start with Transcript.
        Use ⌘F to find examples, ⌘R to reset the example, and ⌘0 to fit the preview.
        --list shows the available IDs and variants.
        --review renders the requested components offscreen in .build/playground-review/.
        """
    )
} else if args.contains("--list") {
    for story in Catalog.all { print("\(story.id)\t\(story.title)\t\(story.variants.joined(separator: ", "))") }
} else if args.contains("--review") {
    app.setActivationPolicy(.prohibited)
    try GalleryReview.render(ids: args.filter { $0 != "--review" })
} else {
    let start = args.first.flatMap { id in Catalog.all.first { $0.id == id } } ?? .transcript
    app.setActivationPolicy(.regular)
    let delegate = PlaygroundApp(start: start)
    app.delegate = delegate
    withExtendedLifetime(delegate) { app.run() }
}
