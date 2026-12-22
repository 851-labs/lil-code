import AppKit
import LilCodeClient

/// Exercise the real controls offscreen, without activating the app or reading
/// the user's screen. Optional IDs limit review to particular components.
@MainActor enum GalleryReview {
    static func render(ids: [String]) throws {
        let folder = URL(fileURLWithPath: ".build/pixelbook-review", isDirectory: true)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        // AppKit also consults the application's appearance for the title
        // bar of an unordered window. Keep it in sync with the capture.
        let original = NSApp.appearance
        defer { NSApp.appearance = original }
        NSApp.appearance = NSAppearance(named: .aqua)
        let (window, gallery) = galleryWindow(size: CGSize(width: 1420, height: 870), story: .transcript)
        let stories = Catalog.all.filter { ids.isEmpty || ids.contains($0.id) }
        guard !stories.isEmpty else { throw CocoaError(.fileNoSuchFile) }
        if stories.contains(where: { $0.id == ComponentStory.welcome.id }) { prepareWelcome() }
        for story in stories {
            // Capture the reference appearance even when the Mac is in dark mode.
            let captureStates = [ComponentStory.transcript, .welcome, .composer, .sidebar, .serverAccess]
                .contains { $0.id == story.id }
            gallery.choose(story)
            try capture(window, gallery, url: folder.appendingPathComponent(story.id + ".png"))
            if story.id == ComponentStory.markdown.id || story.id == ComponentStory.surfaces.id {
                gallery.toggleInspector()
                if let code = gallery.stage.sections.first?.code, code.example.isCollapsible {
                    code.toggle.invoke()
                }
                try capture(window, gallery, url: folder.appendingPathComponent(story.id + "-source.png"))
                gallery.toggleInspector()
            }
            if captureStates {
                for index in story.variants.indices {
                    let slug = story.variants[index].lowercased().replacingOccurrences(of: " ", with: "-")
                    gallery.stage.reveal(index)
                    try capture(
                        window, gallery, url: folder.appendingPathComponent(story.id + "-" + slug + ".png"))
                }
                NSApp.appearance = NSAppearance(named: .darkAqua)
                let darkState =
                    switch story.id {
                    case ComponentStory.transcript.id: 5
                    case ComponentStory.serverAccess.id: story.variants.count - 2
                    default: 0
                    }
                gallery.stage.reveal(darkState)
                try capture(window, gallery, url: folder.appendingPathComponent(story.id + "-dark.png"))
                if story.id == ComponentStory.welcome.id {
                    gallery.stage.reveal(1)
                    try capture(
                        window, gallery, url: folder.appendingPathComponent("welcome-first-thread-dark.png"))
                }
                NSApp.appearance = NSAppearance(named: .aqua)
            }
        }
        window.setContentSize(CGSize(width: 830, height: 570))
        gallery.choose(.transcript)
        try capture(window, gallery, url: folder.appendingPathComponent("compact.png"))
        gallery.stage.clear()
    }

    /// Only --review waits for both stills. Live controls never wait for
    /// shader compilation, and machines without Metal use the native fallback.
    static func prepareWelcome() {
        guard !WelcomeView.hasPreparedArtwork else { return }
        var finished = false
        let preparation = Task { @MainActor in
            try? await WelcomeView.prepareArtwork()
            finished = true
        }
        let deadline = Date().addingTimeInterval(8)
        while !finished && Date() < deadline {
            RunLoop.main.run(until: Date().addingTimeInterval(0.01))
        }
        preparation.cancel()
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
        let bitmap = try snapshot(gallery)
        guard let data = bitmap.representation(using: .png, properties: [:]) else {
            throw CocoaError(.fileWriteUnknown)
        }
        try data.write(to: url, options: .atomic)
        print(url.lastPathComponent)
    }

    static func snapshot(_ gallery: Gallery) throws -> NSBitmapImageRep {
        precondition(gallery.window?.isVisible == false)
        let view = gallery.superview ?? gallery
        guard let bitmap = view.bitmapImageRepForCachingDisplay(in: view.bounds) else {
            throw CocoaError(.fileWriteUnknown)
        }
        // The split-view accessory's native scroll edge punches a transparent
        // hole through cacheDisplay in an unordered window. Ask AppKit to draw
        // the visible document directly, clipped below the pinned search field.
        let navigator = gallery.navigator
        let list = navigator.list
        let hidden = list.isHidden
        var preview: NSImageView?
        if !hidden, !gallery.sidebarHidden, let document = list.documentView {
            let visible = list.documentVisibleRect.divided(
                atDistance: list.topPadding, from: document.isFlipped ? .minYEdge : .maxYEdge
            ).remainder
            if !visible.isEmpty, let rows = document.bitmapImageRepForCachingDisplay(in: visible) {
                document.cacheDisplay(in: visible, to: rows)
                let image = NSImage(size: visible.size)
                image.addRepresentation(rows)
                let snapshot = NSImageView(image: image)
                snapshot.frame = document.convert(visible, to: navigator.content)
                list.isHidden = true
                navigator.content.addSubview(snapshot)
                preview = snapshot
            }
        }
        defer {
            preview?.removeFromSuperview()
            list.isHidden = hidden
        }
        // Subsequent cacheDisplay passes can reuse a solid white search
        // bezel in Dark Aqua. Rebuild the native bezel before each capture.
        if navigator.search.isBezeled {
            navigator.search.isBezeled = false
            navigator.search.isBezeled = true
        }
        view.cacheDisplay(in: view.bounds, to: bitmap)
        return bitmap
    }
}
