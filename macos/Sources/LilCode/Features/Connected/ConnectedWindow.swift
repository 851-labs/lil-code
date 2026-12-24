import AppKit

/// A single native editor, navigation history and scroll position per window.
/// None of these objects are replaced on a snapshot or a reconnect.
@MainActor package final class ConnectedWindow {
    private let application: Application
    private let connection: WindowConnection
    package var conversations: ConversationFeature { application.model.conversations }
    package var window: NSWindow { application.window }
    package var composing: Bool { application.root.composer.editor.hasMarkedText() }
    package var input: String { application.root.composer.editor.string }
    package func showSidebarNotice(_ message: String) { application.root.sidebar.showNotice(message) }
    package func confirmSection(_ temporary: String, as id: String) {
        connection.confirmSection(temporary, as: id)
    }
    package var onIntent: (WindowIntent) -> Void {
        get { connection.send }
        set { connection.send = newValue }
    }
    package var requestClose: (() -> Bool)? {
        get { application.requestClose }
        set { application.requestClose = newValue }
    }
    package var didClose: (() -> Void)? {
        get { application.didClose }
        set { application.didClose = newValue }
    }
    package var canReopenDraft: () -> Bool {
        get { application.canReopenDraft }
        set { application.canReopenDraft = newValue }
    }

    package init(
        state: ConnectedState, preferences: DisplayPreferences = .init(), updates: (any UpdateCommands)? = nil
    ) {
        connection = WindowConnection(state)
        application = Application(model: ConversationModel(connection: connection), preferences: preferences)
        application.updates = updates
        let screen = NSScreen.main?.visibleFrame.size ?? CGSize(width: 1440, height: 900)
        application.prepare(size: .init(width: min(1240, screen.width - 60), height: min(860, screen.height - 50)))
        window.tabbingMode = .disallowed
    }

    package func render(_ state: ConnectedState) {
        application.model.apply(state)
    }

    package func show(cascadeFrom point: NSPoint? = nil) {
        if let point { window.cascadeTopLeft(from: point) } else { window.center() }
        window.makeKeyAndOrderFront(nil)
        window.makeFirstResponder(application.root.composer.editor)
    }

    package func focus() {
        window.makeFirstResponder(application.root.composer.editor)
    }

    package func welcome() {
        focus()
        WelcomeTransition.reveal(application.root)
    }

    package func menus() -> NSMenu { application.makeMenus() }
}
