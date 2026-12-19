import Sparkle

/// Use Sparkle's standard windows and consent prompt. Intercept the user's install replies
/// before handing them back to Sparkle, including the resume and retry paths.
@MainActor final class UpdateDriver: SPUStandardUserDriver, SPUUpdaterDelegate {
    private let configuration: UpdateConfiguration
    private let gate: InstallationGate

    init(configuration: UpdateConfiguration, gate: InstallationGate) {
        self.configuration = configuration
        self.gate = gate
        super.init(hostBundle: .main, delegate: nil)
    }

    func feedURLString(for updater: SPUUpdater) -> String? { configuration.feed }

    override func showUserInitiatedUpdateCheck(cancellation: @escaping () -> Void) {
        gate.freshCheck()
        super.showUserInitiatedUpdateCheck(cancellation: cancellation)
    }

    func updater(_ updater: SPUUpdater, didFinishLoading appcast: SUAppcast) {
        gate.freshCheck()
    }

    func updater(
        _ updater: SPUUpdater, shouldProceedWithUpdate item: SUAppcastItem, updateCheck: SPUUpdateCheck
    ) throws {
        guard Self.accepts(item) else {
            throw NSError(
                domain: "LilCodeUpdates", code: 1,
                userInfo: [NSLocalizedDescriptionKey: "Lil Code could not verify this update."])
        }
    }

    private static func accepts(_ item: SUAppcastItem) -> Bool {
        guard item.signingValidationStatus == .succeeded, item.installationType == "application",
            let archive = item.fileURL, UpdateConfiguration.isHTTPS(archive)
        else { return false }
        return [item.releaseNotesURL, item.fullReleaseNotesURL, item.infoURL]
            .compactMap { $0 }.allSatisfy(UpdateConfiguration.isHTTPS)
    }

    override func showUpdateFound(
        with item: SUAppcastItem, state: SPUUserUpdateState,
        reply: @escaping (SPUUserUpdateChoice) -> Void
    ) {
        // Sparkle does not call shouldProceedWithUpdate when resuming an installation.
        if state.stage == .installing { gate.ready(reply: reply) }
        guard Self.accepts(item) else {
            if state.stage == .installing { gate.choose(.skip) } else { reply(.dismiss) }
            return
        }
        super.showUpdateFound(with: item, state: state) { [gate] choice in
            if state.stage == .installing {
                gate.choose(choice, resuming: true)
            } else {
                if choice == .install { gate.beginDownload() }
                reply(choice)
            }
        }
    }

    override func showReady(toInstallAndRelaunch reply: @escaping (SPUUserUpdateChoice) -> Void) {
        gate.ready(reply: reply)
        super.showReady { [gate] choice in gate.choose(choice) }
    }

    override func showInstallingUpdate(
        withApplicationTerminated terminated: Bool, retryTerminatingApplication: @escaping () -> Void
    ) {
        super.showInstallingUpdate(withApplicationTerminated: terminated) { [gate] in
            if !terminated { gate.retryTermination(retryTerminatingApplication) }
        }
    }

    func updaterShouldRelaunchApplication(_ updater: SPUUpdater) -> Bool {
        gate.canRelaunch()
    }

    func updater(
        _ updater: SPUUpdater, didFinishUpdateCycleFor updateCheck: SPUUpdateCheck, error: Error?
    ) {
        gate.finishCycle()
    }
}
