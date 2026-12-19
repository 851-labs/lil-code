import Sparkle
import Testing

@testable import LilCodeUpdates

@MainActor private final class Session {
    var work: String?
    var changed: String?
    var attempts = 0
    var ends = 0
    var replies: [SPUUserUpdateChoice] = []
    var messages: [String] = []

    lazy var gate = makeGate()

    private func makeGate() -> InstallationGate {
        InstallationGate(
            prepare: { @MainActor [unowned self] in
                attempts += 1
                await Task.yield()
                return work
            },
            blocker: { [unowned self] in changed },
            explain: { [unowned self] in messages.append($0) },
            ended: { [unowned self] in ends += 1 })

    }

    func stage() {
        gate.ready { [unowned self] in replies.append($0) }
    }

    func install() async {
        stage()
        gate.choose(.install)
        await gate.preparation?.value
    }
}

@MainActor @Test func noInstallWithoutApprovalOrOnOrdinaryQuit() {
    let session = Session()
    let gate = session.gate
    #expect(!gate.canRelaunch())
    #expect(gate.canTerminate())
    #expect(session.attempts == 0)
    gate.beginDownload()
    #expect(!gate.canTerminate())
    gate.finishCycle()  // download canceled or failed
    #expect(gate.canTerminate())
    session.stage()
    gate.choose(.dismiss)
    gate.choose(.install)
    #expect(session.replies == [.skip])
    #expect(!gate.canTerminate())
    gate.finishCycle()
    #expect(gate.canTerminate())
    #expect(session.attempts == 0)
}

@MainActor @Test func dismissedResumeExplainsCancellationOnlyOnceAfterTheCycleEnds() {
    let session = Session()
    session.stage()
    session.gate.choose(.dismiss, resuming: true)
    #expect(session.replies == [.skip])
    #expect(session.messages.isEmpty)
    session.gate.finishCycle()
    #expect(session.gate.canTerminate())
    #expect(session.attempts == 0)
    #expect(session.messages.first?.contains("No update is scheduled") == true)
    #expect(session.messages.first?.contains("Check for Updates…") == true)

    session.stage()
    session.gate.choose(.skip, resuming: true)
    session.gate.finishCycle()
    session.stage()
    session.gate.choose(.dismiss)
    session.gate.finishCycle()
    #expect(session.messages.count == 1)
}

@MainActor @Test func quitAtReadyCancelsStagedInstallAndAllowsNextQuit() {
    let session = Session()
    session.stage()
    #expect(!session.gate.canTerminate())
    #expect(session.replies == [.skip])
    session.gate.finishCycle()
    #expect(session.gate.canTerminate())
    #expect(session.attempts == 0)
}

@MainActor
@Test(arguments: ["Active turn", "Pending approval", "Live terminal", "Unknown helper", "Unsaved draft"])
func busyVetoCancelsReadyOrResumedInstallerAndAllowsExplicitRetry(reason: String) async {
    let session = Session()
    session.work = reason
    await session.install()
    #expect(session.replies == [.skip])
    #expect(session.messages.first?.contains(reason) == true)
    #expect(!session.gate.canRelaunch())
    session.gate.finishCycle()
    session.work = nil
    #expect(session.gate.canTerminate())
    #expect(session.attempts == 1)
    await session.install()
    #expect(session.attempts == 2)
    #expect(session.replies == [.skip, .install])
    #expect(session.gate.canRelaunch())
    #expect(session.gate.canTerminate())
}

@MainActor @Test func recheckAfterPreparationCanCancelWithoutInstalling() async {
    let session = Session()
    session.changed = "A different helper is running."
    await session.install()
    #expect(session.replies == [.skip])
    #expect(!session.gate.canRelaunch())
    session.gate.finishCycle()
    #expect(session.gate.canTerminate())
}

@MainActor @Test func lateChangeRequiresFreshConsentEvenIfItClears() async {
    let session = Session()
    await session.install()
    #expect(session.gate.canRelaunch())
    session.changed = "A new draft was opened."
    #expect(!session.gate.canTerminate())
    session.changed = nil
    #expect(!session.gate.canTerminate())
    var retries = 0
    session.gate.retryTermination { retries += 1 }
    session.gate.retryTermination { retries += 1 }
    await session.gate.preparation?.value
    #expect(retries == 1)
    #expect(session.attempts == 2)
    #expect(session.gate.canRelaunch())
    #expect(session.gate.canTerminate())
}

@MainActor @Test func freshCheckClearsVetoAfterInstallerDisappearsEvenIfFetchFails() async {
    let session = Session()
    await session.install()
    session.changed = "A local turn started."
    #expect(!session.gate.canRelaunch())
    session.gate.finishCycle()
    #expect(!session.gate.canTerminate())  // An installer may still be staged.
    session.gate.freshCheck()
    session.gate.finishCycle()  // no update or the fresh feed request failed
    #expect(session.gate.canTerminate())
    #expect(!session.gate.canRelaunch())
}

@MainActor @Test func cancellingPreparationDiscardsStaleReply() async {
    let session = Session()
    session.stage()
    session.gate.choose(.install)
    let preparation = session.gate.preparation
    #expect(!session.gate.canTerminate())
    session.gate.finishCycle()
    await preparation?.value
    #expect(session.replies.isEmpty)
    #expect(!session.gate.canRelaunch())
    #expect(session.gate.canTerminate())
    #expect(session.ends == 1)
}

@MainActor @Test func abortedInstallReleasesEachPreparedWorkspaceExactlyOnce() async {
    let session = Session()
    session.stage()
    session.gate.choose(.dismiss)
    session.gate.finishCycle()
    #expect(session.ends == 0)
    await session.install()
    #expect(session.gate.canRelaunch())
    #expect(session.ends == 0)
    session.gate.finishCycle()
    session.gate.finishCycle()
    #expect(session.ends == 1)
    await session.install()
    session.changed = "An active task appeared."
    #expect(!session.gate.canRelaunch())
    session.gate.finishCycle()
    #expect(session.ends == 2)
    #expect(!session.gate.canTerminate())
}
