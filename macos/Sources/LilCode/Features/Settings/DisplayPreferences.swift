import Foundation
import Observation

/// Shared within one application or sample workspace. Only a caller that
/// owns a defaults domain can opt in to writing it.
@MainActor @Observable package final class DisplayPreferences {
    private let defaults: UserDefaults?
    var panelAnimations: Bool {
        didSet {
            guard panelAnimations != oldValue else { return }
            defaults?.set(panelAnimations, forKey: "LilCode.panelAnimations")
        }
    }
    var showTimestamps: Bool {
        didSet {
            guard showTimestamps != oldValue else { return }
            defaults?.set(showTimestamps, forKey: "LilCode.showTimestamps")
        }
    }

    package init(defaults: UserDefaults? = nil) {
        self.defaults = defaults
        panelAnimations = defaults?.object(forKey: "LilCode.panelAnimations") as? Bool ?? true
        showTimestamps = defaults?.object(forKey: "LilCode.showTimestamps") as? Bool ?? true
    }

    /// Observation fires before the write. Re-read and subscribe again on the
    /// next main actor turn so simultaneous edits are applied together.
    func observe(_ changed: @escaping @MainActor () -> Void) -> (animations: Bool, timestamps: Bool) {
        withObservationTracking {
            (panelAnimations, showTimestamps)
        } onChange: {
            Task { @MainActor in changed() }
        }
    }
}
