import AppKit
import LilCodeUpdates
import Sparkle

func finish(_ status: Int32, _ message: String) -> Never {
    print(message)
    fflush(nil)
    exit(status)
}

// Fail before creating an application or touching preferences if the harness
// is launched outside its temporary home.
let home = URL(fileURLWithPath: NSHomeDirectory()).resolvingSymlinksInPath()
let root = Bundle.main.bundleURL.deletingLastPathComponent().resolvingSymlinksInPath()
guard root.lastPathComponent.hasPrefix("lil-code-update-probe."),
    home.deletingLastPathComponent().path == root.path, CommandLine.arguments.count > 1
else { finish(7, "Home isolation unavailable") }
let mode = CommandLine.arguments[1]

final class FixtureProtocol: URLProtocol {
    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func startLoading() {
        guard let url = request.url, url.host?.hasSuffix(".invalid") == true,
            url.absoluteString == Bundle.main.infoDictionary?["SUFeedURL"] as? String
        else { finish(10, "Unexpected request") }
        let path = Bundle.main.url(forResource: mode, withExtension: "xml")!
        let data = try! Data(contentsOf: path)
        print("URLProtocol served \(mode) fixture for pinned HTTPS address")
        fflush(nil)
        let response = HTTPURLResponse(
            url: url, statusCode: 200, httpVersion: "HTTP/1.1",
            headerFields: ["Content-Type": "application/rss+xml", "Content-Length": "\(data.count)"])!
        client!.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client!.urlProtocol(self, didLoad: data)
        client!.urlProtocolDidFinishLoading(self)
    }
    override func stopLoading() {}
}

@MainActor final class App: NSObject, NSApplicationDelegate {
    var accepted = 0
    var skipped = false
    var requestedAgain = false
    var current: SPUUpdater?
    let updates = UpdateController(
        prepareForInstall: { finish(8, "Unexpected install") },
        installationBlocker: { finish(9, "Unexpected gate") })
    func applicationDidFinishLaunching(_ notification: Notification) {
        NotificationCenter.default.addObserver(
            self, selector: #selector(found), name: .init("SUUpdaterDidFindValidUpdateNotification"),
            object: nil)
        NotificationCenter.default.addObserver(
            self, selector: #selector(nothing), name: .init("SUUpdaterDidNotFindUpdateNotification"),
            object: nil)
        updates.start()
        let bar = NSMenu()
        let item = bar.addItem(withTitle: "App", action: nil, keyEquivalent: "")
        let menu = NSMenu(title: "App")
        item.submenu = menu
        menu.addItem(updates.makeMenuItem())
        NSApp.mainMenu = bar
        menu.update()
        let command = menu.item(at: 0)!
        print("Registered \(command.title) enabled=\(command.isEnabled)")
        fflush(nil)
        guard command.isEnabled else { finish(6, "Disabled update command") }
        menu.performActionForItem(at: 0)
        let timer = Timer(
            timeInterval: 0.10, target: self, selector: #selector(inspect), userInfo: nil, repeats: true)
        RunLoop.main.add(timer, forMode: .common)
    }
    @objc func found(_ note: Notification) {
        let item = note.userInfo?.values.compactMap { $0 as? SUAppcastItem }.first
        guard mode == "valid", item?.signingValidationStatus == .succeeded, item?.versionString == "2",
            item?.displayVersionString == "0.2.0", item?.minimumSystemVersion == "15.0",
            item?.hardwareRequirements.contains("arm64") == true, item?.channel == nil,
            item?.fileURL?.lastPathComponent == "Lil-Code-0.2.0-2-arm64.dmg"
        else {
            finish(11, "Unexpected accepted item")
        }
        guard let updater = note.object as? SPUUpdater, !updater.automaticallyDownloadsUpdates else {
            finish(18, "Automatic download enabled")
        }
        accepted += 1
        current = updater
        print("Accepted version 2 with Sparkle signingValidationStatus == .succeeded")
        if accepted == 2 && requestedAgain {
            finish(0, "A manual recheck found the same version after Skip This Version")
        }
    }
    @objc func nothing(_ note: Notification) { finish(12, "No update") }
    @objc func inspect() {
        if let current, mode == "valid" {
            if !skipped {
                func buttons(_ view: NSView) -> [NSButton] {
                    let here = (view as? NSButton).map { [$0] } ?? []
                    return here + view.subviews.flatMap(buttons)
                }
                let all = NSApp.windows.compactMap(\.contentView).flatMap(buttons)
                guard
                    !all.contains(where: {
                        $0.title.hasPrefix("Automatically download") && !$0.isHiddenOrHasHiddenAncestor
                    })
                else {
                    finish(16, "Automatic installation offered")
                }
                guard
                    let skip = all.first(where: {
                        $0.title == "Skip This Version" && !$0.isHiddenOrHasHiddenAncestor
                    })
                else { return }
                guard
                    all.contains(where: { $0.title == "Install Update" && !$0.isHiddenOrHasHiddenAncestor })
                else {
                    finish(14, "Missing installation confirmation")
                }
                skipped = true
                print("Choosing Skip This Version in Sparkle's standard AppKit prompt")
                skip.performClick(nil)
            } else if !requestedAgain, !current.sessionInProgress {
                guard updates.canTerminate(), let menu = NSApp.mainMenu?.item(at: 0)?.submenu else {
                    finish(15, "A declined update prevented ordinary quit")
                }
                requestedAgain = true
                menu.update()
                menu.performActionForItem(at: 0)
            }
        }
        guard let window = NSApp.modalWindow else { return }
        func strings(_ view: NSView) -> [String] {
            let fields = (view as? NSTextField).map { [$0.stringValue] } ?? []
            return fields + view.subviews.flatMap(strings)
        }
        let output = strings(window.contentView!).joined(separator: " ")
        let expected = [
            "invalid": "improperly signed", "unsigned": "improperly signed",
            "wrong-identifier": "parsing the update feed",
            "insecure-archive": "could not verify this update",
        ]
        let expectedRejection = expected[mode].map { output.contains($0) } ?? false
        finish(expectedRejection ? 0 : 13, "Sparkle reported " + output)
    }
}
// The probe process serves only our in-memory fixture. The sandbox blocks outbound IP.
extension URLSessionConfiguration {
    @objc class func fixtureConfiguration() -> URLSessionConfiguration {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [FixtureProtocol.self]
        return config
    }
}
let original = class_getClassMethod(
    URLSessionConfiguration.self, #selector(getter: URLSessionConfiguration.default))!
let fixture = class_getClassMethod(
    URLSessionConfiguration.self, #selector(URLSessionConfiguration.fixtureConfiguration))!
method_exchangeImplementations(original, fixture)
let app = NSApplication.shared
app.setActivationPolicy(.prohibited)
let delegate = App()
app.delegate = delegate
DispatchQueue.global().asyncAfter(deadline: .now() + 8) { finish(5, "Timed out") }
withExtendedLifetime(delegate) { app.run() }
