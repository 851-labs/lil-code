import AppKit
import Sparkle

@MainActor protocol UpdateChecking: AnyObject {
    var canCheckForUpdates: Bool { get }
    func start() throws
    func checkForUpdates()
}

extension SPUUpdater: UpdateChecking {}

/// Retain one instance for the Lil Code application delegate's lifetime.
@MainActor public final class UpdateController: NSObject, NSMenuItemValidation {
    private let gate: InstallationGate
    private var makeUpdater: (() -> (any UpdateChecking)?)?
    private var updater: (any UpdateChecking)?
    private var unavailable = "Updates are unavailable in this build."

    /// Both hooks return a user-facing reason to defer, or nil on success.
    /// Only an explicit install request can start asynchronous preparation.
    /// The final blocker must be a quick, synchronous check of the prepared state.
    public convenience init(
        prepareForInstall: @escaping @MainActor () async -> String?,
        installationBlocker: @escaping @MainActor () -> String?,
        installationEnded: @escaping @MainActor () -> Void = {}
    ) {
        let gate = InstallationGate(
            prepare: prepareForInstall, blocker: installationBlocker, explain: Self.explain,
            ended: installationEnded)
        self.init(gate: gate, info: Bundle.main.infoDictionary ?? [:]) { configuration in
            let driver = UpdateDriver(configuration: configuration, gate: gate)
            return SPUUpdater(
                hostBundle: .main, applicationBundle: .main, userDriver: driver, delegate: driver)
        }
    }

    init(
        gate: InstallationGate, info: [String: Any],
        makeUpdater: @escaping (UpdateConfiguration) -> any UpdateChecking
    ) {
        self.gate = gate
        self.makeUpdater = { UpdateConfiguration(info).map(makeUpdater) }
    }

    /// Call once from applicationDidFinishLaunching. Unconfigured builds stay offline.
    public func start() {
        guard let makeUpdater else { return }
        self.makeUpdater = nil
        guard let updater = makeUpdater() else { return }
        do {
            try updater.start()
            self.updater = updater
        } catch {
            unavailable = "The update service could not start. Try reopening Lil Code."
        }
    }

    public func makeMenuItem() -> NSMenuItem {
        let item = NSMenuItem(
            title: "Check for Updates…", action: #selector(checkForUpdates(_:)), keyEquivalent: "")
        item.target = self
        item.isEnabled = validateMenuItem(item)
        return item
    }

    public func validateMenuItem(_ menuItem: NSMenuItem) -> Bool {
        menuItem.toolTip = updater == nil ? unavailable : nil
        return updater?.canCheckForUpdates == true
    }

    @objc private func checkForUpdates(_ sender: Any?) {
        guard let updater, updater.canCheckForUpdates else { return }
        updater.checkForUpdates()
    }

    /// Call before terminating and before closing the last window. Ordinary quits never stop a helper.
    public func canTerminate() -> Bool { gate.canTerminate() }

    private static func explain(_ reason: String) {
        let alert = NSAlert()
        alert.messageText = "Lil Code update paused"
        alert.informativeText = reason
        alert.runModal()
    }
}
