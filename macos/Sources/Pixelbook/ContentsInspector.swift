import AppKit
import LilCodeUI

/// The rows point at the mounted sections. Following a scroll updates the
/// selection without activating a row or moving keyboard focus.
final class ContentsInspector: MaterialPane {
    let list = NavigationList<Int>("Table of Contents")
    let backdrop = ToolbarBackdrop()

    init() {
        super.init(.inspector)
        content.add(list, backdrop)
        backdrop.track(list)
    }
    required init?(coder: NSCoder) { nil }

    func display(_ titles: [String]) {
        let rows = titles.enumerated().map { index, title in
            var row = NavigationItem(index, title, height: 29)
            row.toolTip = title
            return row
        }
        list.apply(rows, selected: rows.first?.id, reveal: rows.first?.id, animated: false)
    }

    func select(_ index: Int) {
        guard list.items.indices.contains(index), list.selectedID != index else { return }
        list.apply(list.items, selected: index, reveal: index, animated: false)
    }

    override func layout() {
        super.layout()
        let bar = ToolbarLayout(in: window)
        let resized = list.frame.height != bounds.height
        list.topPadding = bar.height + 4
        list.frame = bounds
        backdrop.place(0, 0, bounds.width, bar.height)
        if resized, let selected = list.selectedID { list.reveal(selected) }
    }
}
