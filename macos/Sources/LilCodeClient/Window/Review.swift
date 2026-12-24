import AppKit
import LilCodeUI

/// Render actual AppKit views in an unordered window. No activation, screen capture or input events.
@MainActor package enum Review {
    package static func snapshot<ID: Hashable>(
        _ view: NSView, sidebar: MaterialPane, list: NavigationList<ID>
    ) throws -> NSBitmapImageRep {
        precondition(view.window?.isVisible == false)
        guard let bitmap = view.bitmapImageRepForCachingDisplay(in: view.bounds) else {
            throw CocoaError(.fileWriteUnknown)
        }
        // The split-view accessory's native scroll edge punches a transparent
        // hole through cacheDisplay in an unordered window. Ask AppKit to draw
        // the visible document directly, clipped below the pinned header.
        let hidden = list.isHidden
        var preview: NSImageView?
        if !hidden, sidebar.window === view.window, !sidebar.isHiddenOrHasHiddenAncestor,
            let document = list.documentView
        {
            let visible = list.documentVisibleRect.divided(
                atDistance: list.topPadding, from: document.isFlipped ? .minYEdge : .maxYEdge
            ).remainder
            if !visible.isEmpty, let rows = document.bitmapImageRepForCachingDisplay(in: visible) {
                document.cacheDisplay(in: visible, to: rows)
                let image = NSImage(size: visible.size)
                image.addRepresentation(rows)
                let snapshot = NSImageView(image: image)
                snapshot.frame = document.convert(visible, to: sidebar.content)
                list.isHidden = true
                sidebar.content.addSubview(snapshot)
                preview = snapshot
            }
        }
        defer {
            preview?.removeFromSuperview()
            list.isHidden = hidden
        }
        view.cacheDisplay(in: view.bounds, to: bitmap)
        return bitmap
    }

    static func render() throws {
        let folder = URL(fileURLWithPath: ".build/review", isDirectory: true)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let model = ConversationModel(client: MockClient())
        model.perform(.newThread)
        let root = Content(model: model)
        let window = makeWindow(content: root, size: CGSize(width: 1220, height: 840))
        let editor = root.composer.editor
        func capture(_ name: String, target: NSWindow? = nil) throws {
            let window = target ?? window
            precondition(!window.isVisible && editor === root.composer.editor)
            window.layoutIfNeeded()
            root.layoutSubtreeIfNeeded()
            let content = window.contentView!
            content.layoutSubtreeIfNeeded()
            let view = content.superview ?? content
            let bitmap = try snapshot(view, sidebar: root.sidebar, list: root.sidebar.list)
            guard let data = bitmap.representation(using: .png, properties: [:]) else {
                throw CocoaError(.fileWriteUnknown)
            }
            let url = folder.appendingPathComponent(name + ".png")
            try data.write(to: url)
            print(url.path)
        }
        try capture("new-thread")
        model.perform(.select(model.threads[0].id))
        try capture("conversation")
        root.toggleChanges()
        try capture("changes")
        root.changes?.divider.resize(465)
        try capture("wide-inspector")
        root.changes?.divider.reset()
        root.toggleChanges()
        root.toggleCommands()
        try capture("commands")
        root.toggleCommands()
        let settings = SettingsContent(model: model, preferences: root.preferences)
        let settingsWindow = makeSettingsWindow(content: settings)
        try capture("settings", target: settingsWindow)
        settings.select(.accounts)
        try capture("accounts", target: settingsWindow)
        settings.select(.shortcuts)
        try capture("shortcuts", target: settingsWindow)
        root.toggleSidebar()
        try capture("no-sidebar")
        root.toggleSidebar()
        model.perform(.select(model.threads[2].id))
        try capture("approval")
        model.perform(.select(model.threads[7].id))
        try capture("failure")
        window.setContentSize(.init(width: 760, height: 560))
        model.perform(.newThread)
        model.perform(.chooseProject("lil-code"))
        model.perform(.location(.worktree))
        model.perform(.host(.mini))
        try capture("compact-disconnected")
        model.perform(.account("personal"))
        model.perform(.access(.readOnly))
        editor.insertText(
            "Please review the keyboard shortcuts and the sidebar focus behavior.",
            replacementRange: NSRange(location: 0, length: 0))
        try capture("compact-draft")
        model.perform(.select(model.threads[0].id))
        try capture("compact-conversation")
        root.toggleChanges()
        try capture("compact-changes")
        root.toggleChanges()
        settingsWindow.setContentSize(.init(width: 700, height: 484))
        settings.select(.accounts)
        try capture("compact-accounts", target: settingsWindow)
        model.perform(.newThread)
        model.perform(.chooseProject("lil-code"))
        window.setContentSize(.init(width: 1220, height: 840))
        root.composer.send()
        try capture("streaming")
        model.perform(.stop)
        model.perform(.newThread)
        precondition(root.composer.editor === editor)
    }
}
