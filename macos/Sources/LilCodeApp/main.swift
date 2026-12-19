import LilCodeClient
import LilCodeUpdates

extension UpdateController: UpdateCommands {}

if CommandLine.arguments.contains("--simulate") || CommandLine.arguments.contains("--review") {
    try startLilCode()
} else {
    // Installation stays disabled until the app can prove the local service is safe to replace.
    let unavailable = "Connect to the local service before installing this update."
    let updates = UpdateController(prepareForInstall: { unavailable }, installationBlocker: { unavailable })
    try startLilCode(updates: updates)
}
