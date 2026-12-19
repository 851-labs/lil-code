import AppKit
import LilCodeClient

/// Exercise the real controls offscreen, without activating the app or reading
/// the user's screen. Optional IDs limit review to particular components.
@MainActor enum GalleryReview {
    static func render(ids: [String]) throws {
        let folder = URL(fileURLWithPath: ".build/pixelbook-review", isDirectory: true)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let (window, gallery) = galleryWindow(size: CGSize(width: 1220, height: 870), story: .transcript)
        let stories = Catalog.all.filter { ids.isEmpty || ids.contains($0.id) }
        guard !stories.isEmpty else { throw CocoaError(.fileNoSuchFile) }
        for story in stories {
            // Capture the reference appearance even when the Mac is in dark mode.
            if story.hasStateMenu { window.appearance = NSAppearance(named: .aqua) }
            gallery.choose(story)
            try capture(window, gallery, url: folder.appendingPathComponent(story.id + ".png"))
            if story.hasStateMenu {
                for index in story.variants.indices {
                    let slug = story.variants[index].lowercased().replacingOccurrences(of: " ", with: "-")
                    gallery.stage.reveal(index)
                    try capture(
                        window, gallery, url: folder.appendingPathComponent(story.id + "-" + slug + ".png"))
                }
                window.appearance = NSAppearance(named: .darkAqua)
                gallery.stage.reveal(story.id == ComponentStory.transcript.id ? 5 : story.variants.count - 2)
                try capture(window, gallery, url: folder.appendingPathComponent(story.id + "-dark.png"))
                window.appearance = nil
            }
        }
        window.appearance = NSAppearance(named: .aqua)
        window.setContentSize(CGSize(width: 830, height: 570))
        gallery.choose(.transcript)
        try capture(window, gallery, url: folder.appendingPathComponent("compact.png"))
        gallery.stage.clear()
    }

    static func capture(_ window: NSWindow, _ gallery: Gallery, url: URL) throws {
        precondition(!window.isVisible)
        window.layoutIfNeeded()
        gallery.layoutSubtreeIfNeeded()
        if let scene = gallery.stage.sections.first?.example.view as? StressScene {
            let limit = Date().addingTimeInterval(4)
            while scene.canvas.prepared?.imageLoaded != true && Date() < limit {
                RunLoop.main.run(until: Date().addingTimeInterval(0.01))
            }
            guard scene.canvas.prepared != nil else { throw CocoaError(.fileReadUnknown) }
        }
        let view = gallery.superview ?? gallery
        guard let bitmap = view.bitmapImageRepForCachingDisplay(in: view.bounds) else {
            throw CocoaError(.fileWriteUnknown)
        }
        view.cacheDisplay(in: view.bounds, to: bitmap)
        guard let data = bitmap.representation(using: .png, properties: [:]) else {
            throw CocoaError(.fileWriteUnknown)
        }
        try data.write(to: url, options: .atomic)
        print(url.lastPathComponent)
    }
}
