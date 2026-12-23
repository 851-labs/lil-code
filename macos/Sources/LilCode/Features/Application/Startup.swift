import AppKit

@MainActor package func startLilCode() throws {
    let app = NSApplication.shared
    if CommandLine.arguments.contains("--review") {
        app.setActivationPolicy(.prohibited)
        try Review.render()
    } else {
        app.setActivationPolicy(.regular)
        let delegate = Application(workspace: MockWorkspace(preferences: .init(defaults: .standard)))
        delegate.model.perform(.newThread)
        app.delegate = delegate
        withExtendedLifetime(delegate) { app.run() }
    }
}
