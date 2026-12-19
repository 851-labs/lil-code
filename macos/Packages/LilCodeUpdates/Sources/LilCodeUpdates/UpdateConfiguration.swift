import Foundation

/// Read only the packaged configuration. Never switch channels or accept a defaults override.
struct UpdateConfiguration {
    let feed: String

    init?(_ info: [String: Any]) {
        // Property-list booleans bridge to NSNumber, as do integers. Sparkle distinguishes them.
        func flag(_ key: String, _ expected: Bool, optional: Bool = false) -> Bool {
            guard let value = info[key] else { return optional }
            guard let number = value as? NSNumber, CFGetTypeID(number) == CFBooleanGetTypeID() else {
                return false
            }
            return number.boolValue == expected
        }

        guard
            info["CFBundleIdentifier"] as? String == "com.dylanplayer.lil-code",
            info["CFBundlePackageType"] as? String == "APPL",
            info["CFBundleExecutable"] as? String == "lil-code",
            let version = info["CFBundleVersion"] as? String, !version.isEmpty,
            let feed = info["SUFeedURL"] as? String,
            let url = URL(string: feed, encodingInvalidCharacters: false),
            Self.isHTTPS(url), url.query == nil, !url.path.isEmpty,
            let key = info["SUPublicEDKey"] as? String,
            let bytes = Data(base64Encoded: key), bytes.count == 32,
            bytes.base64EncodedString() == key, bytes.contains(where: { $0 != 0 }),
            flag("SURequireSignedFeed", true),
            flag("SURequireFeedBundleIdentifier", true),
            flag("SUVerifyUpdateBeforeExtraction", true),
            flag("SUAllowsKeyRotationBeforeExtraction", false),
            let expiration = info["SUSignedFeedFailureExpirationInterval"] as? NSNumber,
            CFGetTypeID(expiration) == CFNumberGetTypeID(), expiration.doubleValue == 0,
            flag("SUAllowsPackageUpdates", false, optional: true),
            flag("SUAllowsAutomaticUpdates", false),
            flag("SUAutomaticallyUpdate", false, optional: true),
            flag("SUEnableSystemProfiling", false, optional: true),
            flag("SUEnableJavaScript", false, optional: true),
            info["SUEnableAutomaticChecks"] == nil
        else { return nil }
        self.feed = feed
    }

    static func isHTTPS(_ url: URL) -> Bool {
        guard url.scheme?.lowercased() == "https", let host = url.host, !host.isEmpty,
            url.user == nil, url.password == nil, url.fragment == nil,
            !host.contains("$"), !host.contains("%"),
            (1...65535).contains(url.port ?? 443)
        else { return false }
        return true
    }
}
