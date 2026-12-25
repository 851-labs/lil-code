import AppKit
import MisoMacUI

package final class SidebarActions: ToolbarSegments {
    package static let width: CGFloat = 66

    package var search: () -> Void = {}
    package var compose: () -> Void = {}

    package init() {
        super.init(
            "Thread actions",
            items: [
                ("magnifyingglass", Shortcut.palette.help("Open command palette")),
                ("square.and.pencil", Shortcut.newThread.help("New thread")),
            ], width: Self.width)
        onPress = { [weak self] index in
            if index == 0 { self?.search() } else { self?.compose() }
        }
    }
    required init?(coder: NSCoder) { nil }
}
