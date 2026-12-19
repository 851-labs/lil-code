import LilCodeClient
import LilCodeLive
import LilCodeUpdates

extension UpdateController: UpdateCommands {}

if CommandLine.arguments.contains("--simulate") || CommandLine.arguments.contains("--review") {
    try startLilCode()
} else {
    let application = LiveApplication()
    let unavailable = "Reopen Lil Code before trying to install this update."
    application.run {
        UpdateController(
            prepareForInstall: { [weak application] in
                guard let application else { return unavailable }
                return await application.prepareForInstall()
            },
            installationBlocker: { [weak application] in
                guard let application else { return unavailable }
                return application.installationBlocker()
            },
            installationEnded: { [weak application] in application?.endInstallationAttempt() })
    }
}
