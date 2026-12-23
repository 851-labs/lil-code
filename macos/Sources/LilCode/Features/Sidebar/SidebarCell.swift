import AppKit
import LilCodeUI

extension SidebarRow {
    func navigationItem(
        parent: SidebarGroup?, allowsActions: Bool, symbols: inout [String: String]
    ) -> NavigationItem<Item> {
        var entry = NavigationItem(item, title, symbol: symbol, height: height)
        entry.accessibilityLabel = help
        entry.secondary = archived
        entry.indentation = indented ? 8 : 0
        if subtitle.isEmpty {
            entry.detail = detail
        } else {
            entry.subtitle = detail.isEmpty ? subtitle : subtitle + " · " + detail
        }
        entry.trailingSymbol = host.map { Host(rawValue: $0)?.symbol ?? "desktopcomputer" } ?? ""
        if case .thread = item {
            if let icon = symbols[harness] {
                entry.symbol = icon
            } else {
                entry.symbol = HarnessSymbol(provider: harness)?.rawValue ?? "bubble.left"
                symbols[harness] = entry.symbol
            }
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
            if !group.isSection {
                entry.parent = .group(.main)
            }
        case .thread:
            entry.parent = parent.map(Item.group)
            guard allowsActions else { break }
            if archived {
                entry.actions = [.init("arrow.uturn.backward", "Restore " + title)]
            } else {
                let pin = NavigationAction(pinned ? "pin.slash" : "pin", (pinned ? "Unpin " : "Pin ") + title)
                entry.actions = canArchive ? [pin, .init("archivebox", "Archive " + title)] : [pin]
            }
        }
        return entry
    }
}
