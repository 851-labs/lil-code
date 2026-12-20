import AppKit
import LilCodeUI

extension SidebarRow {
    func navigationItem(parent: SidebarGroup?, connected: Bool) -> NavigationItem<Item> {
        var entry = NavigationItem(item, title, symbol: symbol, height: height)
        entry.accessibilityLabel = help
        entry.secondary = archived
        entry.indentation = indented ? 8 : 0
        if subtitle.isEmpty {
            entry.detail = detail
        } else {
            entry.subtitle = detail.isEmpty ? subtitle : subtitle + " · " + detail
        }
        entry.trailingSymbol = host?.symbol ?? ""
        if case .thread = item {
            entry.symbol = HarnessSymbol(provider: harness)?.rawValue ?? "bubble.left"
            entry.indicator = symbol
        }
        entry.indicatorColor =
            switch status {
            case .streaming, .unread: .controlAccentColor
            case .approval: .systemOrange
            case .failure: .systemRed
            default: .secondaryLabelColor
            }
        switch item {
        case .group(let group):
            entry.role = isHeading ? .heading : .group
            entry.expanded = expanded
            if connected { break }
            if group == .main {
                entry.actions = [.init("plus", "New Section…")]
            } else if !group.isSection {
                entry.parent = .group(.main)
                entry.actions = [.init("square.and.pencil", "New thread in " + title)]
            }
        case .thread:
            entry.parent = parent.map(Item.group)
            if connected { break }
            if archived {
                entry.actions = [.init("arrow.uturn.backward", "Restore " + title)]
            } else {
                entry.actions = [.init(pinned ? "pin.slash" : "pin", (pinned ? "Unpin " : "Pin ") + title)]
                if canArchive { entry.actions.append(.init("archivebox", "Archive " + title)) }
            }
        }
        return entry
    }
}
