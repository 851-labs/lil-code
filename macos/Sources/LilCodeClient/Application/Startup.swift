import AppKit

@MainActor package func startLilCode(updates: (any UpdateCommands)? = nil) throws {
    let app = NSApplication.shared
    if CommandLine.arguments.contains("--review") {
        app.setActivationPolicy(.prohibited)
        try Review.render()
    } else {
        app.setActivationPolicy(.regular)
        let delegate = Application(defaults: .standard)
        delegate.updates = updates
        app.delegate = delegate
        withExtendedLifetime(delegate) { app.run() }
    }
}
