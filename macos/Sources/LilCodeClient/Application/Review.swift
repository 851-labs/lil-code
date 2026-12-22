import AppKit

/// Render actual AppKit views in an unordered window. No activation, screen capture or input events.
@MainActor enum Review {
    static func render() throws {
        let folder = URL(fileURLWithPath: ".build/review", isDirectory: true)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let model = ConversationModel(client: MockClient())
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
            guard let bitmap = view.bitmapImageRepForCachingDisplay(in: view.bounds) else {
                throw CocoaError(.fileWriteUnknown)
            }
            view.cacheDisplay(in: view.bounds, to: bitmap)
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
        model.perform(.new("lil-code"))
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
        model.perform(.new("lil-code"))
        window.setContentSize(.init(width: 1220, height: 840))
        root.composer.send()
        try capture("streaming")
        model.perform(.stop)
        model.perform(.new(model.project))
        precondition(root.composer.editor === editor)
    }
}
