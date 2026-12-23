import AppKit

// Invoked by run-dev after staging and verifying the new local bundle.
private func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data((message + "\n").utf8))
    exit(1)
}

let args = CommandLine.arguments
guard args.count == 5, ["install", "update", "reopen"].contains(args[1]) else {
    fail("Use Scripts/run-dev to update Lil Code Dev.")
}
let mode = args[1]
let stage = URL(fileURLWithPath: args[2], isDirectory: true).standardizedFileURL
let identifier = args[3]
let original = args[4]
let previews = URL.applicationSupportDirectory.appending(path: "Lil Code Previews").standardizedFileURL
let directory = previews.appending(path: "Current")
let current = directory.appending(path: "Lil Code Dev.app")
let staged = stage.appending(path: current.lastPathComponent)
let prefix = "com.dylanplayer.lil-code.dev.preview."

func isPreview(_ id: String) -> Bool {
    let suffix = String(id.dropFirst(prefix.count))
    return id.hasPrefix(prefix) && UUID(uuidString: suffix)?.uuidString.lowercased() == suffix
}

guard isPreview(identifier), stage.lastPathComponent.hasPrefix(".stage."),
    stage.deletingLastPathComponent().path == directory.path,
    stage.resolvingSymlinksInPath().path == stage.path
else { fail("Unexpected Dev installation path.") }

func verify(_ url: URL) {
    let check = Process()
    check.executableURL = URL(filePath: "/usr/bin/codesign")
    check.arguments = ["--verify", "--deep", "--strict", "-R=identifier \"\(identifier)\"", url.path]
    guard url.resolvingSymlinksInPath().path == url.path, (try? check.run()) != nil else {
        fail("Could not verify Lil Code Dev.")
    }
    check.waitUntilExit()
    guard check.terminationStatus == 0 else { fail("Lil Code Dev failed verification.") }
}

func checkInstallation() {
    verify(staged)
    var info = stat()
    if mode == "install" {
        guard lstat(current.path, &info) != 0, errno == ENOENT else { fail("Current already exists.") }
    } else {
        guard lstat(current.path, &info) == 0, "\(info.st_dev):\(info.st_ino)" == original else {
            fail("The installed Dev app changed during the build. Try again.")
        }
        verify(current)
    }
}

// Launch Services can retain a stale app record after the process exits.
// Signal 0 only checks existence. A permissions error does not prove exit.
func stillRunning(_ app: NSRunningApplication) -> Bool {
    if app.isTerminated { return false }
    let pid = app.processIdentifier
    return pid <= 0 || kill(pid, 0) == 0 || errno != ESRCH
}

func previousCopies() -> [NSRunningApplication] {
    NSWorkspace.shared.runningApplications.filter { app in
        guard let bundle = app.bundleURL?.standardizedFileURL else { return false }
        let id = app.bundleIdentifier ?? ""
        guard (bundle.path == current.path || isPreview(id)) && stillRunning(app) else { return false }
        if bundle.path == current.path && id != identifier { fail("Unexpected application at Current.") }
        guard bundle.lastPathComponent == current.lastPathComponent,
            bundle.deletingLastPathComponent().deletingLastPathComponent().path == previews.path,
            let executable = app.executableURL?.resolvingSymlinksInPath(),
            executable.path == bundle.appending(path: "Contents/MacOS/lil-code").path
        else {
            if id == identifier { fail("Quit the other copy using this Dev profile, then try again.") }
            return false
        }
        return mode != "reopen" || bundle.path != current.path
    }
}

// Normal Quit can be deferred for saving drafts, or cancelled. Never signal
// helpers, which may still be running a turn after the window closes.
checkInstallation()
let previous = previousCopies()
for app in previous where stillRunning(app) {
    guard app.terminate() || !stillRunning(app) else { fail("Lil Code Dev declined to quit. Nothing replaced.") }
}
let deadline = ProcessInfo.processInfo.systemUptime + 20
while previous.contains(where: stillRunning) {
    guard ProcessInfo.processInfo.systemUptime < deadline else {
        fail("Lil Code Dev is still open. Check for unsaved work or a cancelled quit. Nothing replaced.")
    }
    RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.05))
}
if !previous.isEmpty { checkInstallation() }
guard previousCopies().isEmpty else { fail("Another Dev preview opened during the update. Try again.") }

// The staging directory is beside the app. A single swap keeps Current
// launchable even if the installer is interrupted during replacement.
if mode != "reopen" {
    let options = mode == "install" ? RENAME_EXCL : RENAME_SWAP
    guard renamex_np(staged.path, current.path, UInt32(options)) == 0 else {
        fail("Could not install the new Dev build. The previous version was left in place.")
    }
}
