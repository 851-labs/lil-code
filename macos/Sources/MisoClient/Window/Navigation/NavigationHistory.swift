import MisoMacUI

/// Only record changes of destination. Draft edits, streaming output and
/// revisiting an entry through Back or Forward leave the trail intact.
struct NavigationHistory<Destination: Equatable> {
    private var entries: [Destination]
    private var index = 0
    var current: Destination { entries[index] }
    var canGoBack: Bool { index > 0 }
    var canGoForward: Bool { index + 1 < entries.count }

    init(_ start: Destination) { entries = [start] }

    mutating func replaceCurrent(_ destination: Destination) {
        entries[index] = destination
    }

    mutating func visit(_ destination: Destination) {
        guard current != destination else { return }
        entries.removeSubrange((index + 1)...)
        entries.append(destination)
        index += 1
    }

    mutating func move(_ delta: Int) -> Destination? {
        guard entries.indices.contains(index + delta) else { return nil }
        index += delta
        return current
    }

    @MainActor func update(_ buttons: ToolbarHistoryButtons) {
        buttons.update(back: canGoBack, forward: canGoForward)
    }
}

extension ToolbarHistoryButtons {
    convenience init(_ name: String) {
        self.init(name, back: Shortcut.back.help("Back"), forward: Shortcut.forward.help("Forward"))
    }
}
