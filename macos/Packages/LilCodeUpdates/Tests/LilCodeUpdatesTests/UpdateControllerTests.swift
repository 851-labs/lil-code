import AppKit
import Sparkle
import Testing

@testable import LilCodeUpdates

private func configured() -> [String: Any] {
    [
        "CFBundleIdentifier": "com.dylanplayer.lil-code",
        "CFBundleExecutable": "lil-code",
        "CFBundlePackageType": "APPL",
        "CFBundleVersion": "42",
        "SUFeedURL": "https://updates.example.org/preview/appcast.xml",
        "SUPublicEDKey": Data(0..<32).base64EncodedString(),
        "SURequireSignedFeed": true,
        "SURequireFeedBundleIdentifier": true,
        "SUVerifyUpdateBeforeExtraction": true,
        "SUAllowsKeyRotationBeforeExtraction": false,
        "SUSignedFeedFailureExpirationInterval": 0,
        "SUAllowsAutomaticUpdates": false,
    ]
}

@Test func strictConfigurationSurvivesPropertyListRoundTrip() throws {
    var info = configured()
    info["SUAutomaticallyUpdate"] = false
    info["SUAllowsPackageUpdates"] = false
    info["SUEnableSystemProfiling"] = false
    let data = try PropertyListSerialization.data(fromPropertyList: info, format: .xml, options: 0)
    let plist = try #require(PropertyListSerialization.propertyList(from: data, format: nil) as? [String: Any])
    let config = try #require(UpdateConfiguration(plist))
    #expect(config.feed == "https://updates.example.org/preview/appcast.xml")
    for key in configured().keys {
        var incomplete = configured()
        incomplete[key] = nil
        #expect(UpdateConfiguration(incomplete) == nil, "Missing \(key)")
    }
}

@Test func malformedOrInsecureConfigurationDisablesUpdater() {
    let invalid: [String: [Any]] = [
        "CFBundleIdentifier": ["com.dylanplayer.lil-code.dev", "com.dylanplayer.lil-code.pixelbook", "other"],
        "CFBundleExecutable": ["pixelbook"],
        "CFBundlePackageType": ["BNDL"],
        "CFBundleVersion": ["", 1],
        "SUFeedURL": [
            "file:///feed.xml", "http://example.org/feed.xml", "https:///feed.xml",
            "https://user@example.org/feed.xml", "https://example.org/feed.xml#fragment",
            "https://example.org/feed.xml?channel=other", "https://example.org:70000/feed.xml",
            "https://example.org/foo bar", "https://$(HOST)/feed.xml", 1,
        ],
        "SUPublicEDKey": [
            "", "bad", Data(0..<31).base64EncodedString(), Data(0..<33).base64EncodedString(),
            Data(repeating: 0, count: 32).base64EncodedString(),
        ],
        "SURequireSignedFeed": [false, "YES", 1],
        "SURequireFeedBundleIdentifier": [false, "true", 1],
        "SUVerifyUpdateBeforeExtraction": [false, 1],
        "SUAllowsAutomaticUpdates": [true, 0],
        "SUAutomaticallyUpdate": [true, "false"],
        "SUEnableAutomaticChecks": [true, false],
        "SUEnableSystemProfiling": [true],
        "SUEnableJavaScript": [true],
        "SUAllowsPackageUpdates": [true],
        "SUAllowsKeyRotationBeforeExtraction": [true],
        "SUSignedFeedFailureExpirationInterval": [1, false, "0"],
    ]
    for (key, values) in invalid {
        for value in values {
            var info = configured()
            info[key] = value
            #expect(UpdateConfiguration(info) == nil, "Invalid \(key): \(value)")
        }
    }
}

@MainActor private final class FakeUpdater: UpdateChecking {
    var canCheckForUpdates = true
    var starts = 0
    var checks = 0
    var fail = false

    func start() throws {
        starts += 1
        if fail { throw CocoaError(.fileReadUnknown) }
    }

    func checkForUpdates() { checks += 1 }
}

@MainActor private func controller(_ info: [String: Any], updater: FakeUpdater) -> UpdateController {
    let gate = InstallationGate(
        prepare: {
            Issue.record("A check tried to stop the helper")
            return "Busy"
        },
        blocker: {
            Issue.record("A check asked for installation approval")
            return "Busy"
        },
        explain: { _ in Issue.record("Unexpected alert") })
    return UpdateController(gate: gate, info: info) { _ in updater }
}

@MainActor @Test func unconfiguredBuildsDevAndPixelbookStayOffline() {
    var pixelbook = configured()
    pixelbook["CFBundleIdentifier"] = "com.dylanplayer.lil-code.pixelbook"
    var dev = configured()
    dev["CFBundleIdentifier"] = "com.dylanplayer.lil-code.dev"
    for info in [[:], pixelbook, dev, ["SUFeedURL": "https://example.org/feed.xml"]] {
        let updater = FakeUpdater()
        let updates = controller(info, updater: updater)
        updates.start()
        let item = updates.makeMenuItem()
        #expect(item.title == "Check for Updates…")
        #expect(!item.isEnabled)
        #expect(item.toolTip != nil)
        #expect(updates.canTerminate())
        #expect(updater.starts == 0)
    }
}

@MainActor @Test func menuMirrorsSparkleAndGuardsDirectAction() throws {
    let updater = FakeUpdater()
    let updates = controller(configured(), updater: updater)
    updates.start()
    updates.start()
    let item = updates.makeMenuItem()
    #expect(item.isEnabled)
    #expect(item.toolTip == nil)
    #expect(updater.starts == 1)
    let action = try #require(item.action)
    #expect(NSApplication.shared.sendAction(action, to: item.target, from: item))
    #expect(updater.checks == 1)
    updater.canCheckForUpdates = false
    #expect(!updates.validateMenuItem(item))
    #expect(NSApplication.shared.sendAction(action, to: item.target, from: item))
    #expect(updater.checks == 1)
    #expect(updates.canTerminate())
}

@MainActor @Test func startupErrorLeavesCommandDisabled() {
    let updater = FakeUpdater()
    updater.fail = true
    let updates = controller(configured(), updater: updater)
    updates.start()
    updates.start()
    let item = updates.makeMenuItem()
    #expect(!item.isEnabled)
    #expect(item.toolTip?.contains("could not start") == true)
    #expect(updater.starts == 1)
    #expect(updater.checks == 0)
}

@MainActor @Test func sparkleDelegateMethodsAreVisibleToObjectiveC() throws {
    let config = try #require(UpdateConfiguration(configured()))
    let gate = InstallationGate(prepare: { "Blocked" }, blocker: { "Blocked" }, explain: { _ in })
    let driver = UpdateDriver(configuration: config, gate: gate)
    for selector in [
        "feedURLStringForUpdater:", "updater:shouldProceedWithUpdate:updateCheck:error:",
        "updater:didFinishLoadingAppcast:",
        "updaterShouldRelaunchApplication:", "updater:didFinishUpdateCycleForUpdateCheck:error:",
    ] {
        #expect(driver.responds(to: NSSelectorFromString(selector)), "Missing \(selector)")
    }
}
