import Foundation
import Observation

/// Shared within one application or sample workspace. Only a caller that
/// owns a defaults domain can opt in to writing it.
@MainActor @Observable package final class DisplayPreferences {
    private let defaults: UserDefaults?
    /// Presentation only. Hiding a folder never removes a trusted binding or history.
    var hiddenProjects: Set<String> {
        didSet {
            guard hiddenProjects != oldValue else { return }
            defaults?.set(hiddenProjects.sorted(), forKey: "Miso.hiddenProjects")
        }
    }

    package var panelAnimations: Bool {
        didSet {
            guard panelAnimations != oldValue else { return }
            defaults?.set(panelAnimations, forKey: "Miso.panelAnimations")
        }
    }
    var showTimestamps: Bool {
        didSet {
            guard showTimestamps != oldValue else { return }
            defaults?.set(showTimestamps, forKey: "Miso.showTimestamps")
        }
    }

    package init(defaults: UserDefaults? = nil) {
        self.defaults = defaults
        hiddenProjects = Set(defaults?.stringArray(forKey: "Miso.hiddenProjects") ?? [])
        panelAnimations = defaults?.object(forKey: "Miso.panelAnimations") as? Bool ?? true
        showTimestamps = defaults?.object(forKey: "Miso.showTimestamps") as? Bool ?? true
    }

    /// Observation fires before the write. Re-read and subscribe again on the
    /// next main actor turn so simultaneous edits are applied together.
    func observe(_ changed: @escaping @MainActor () -> Void) -> (animations: Bool, timestamps: Bool) {
        withObservationTracking {
            _ = hiddenProjects
            return (panelAnimations, showTimestamps)
        } onChange: {
            Task { @MainActor in changed() }
        }
    }
}
