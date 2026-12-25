import AppKit
import Testing

@testable import MisoMacUI

@MainActor
struct NavigationRowAlignmentTests {
    @Test func sidebarAndInspectorCenterContentsOnTheVisibleHighlight() throws {
        _ = NSApplication.shared
        let list = NavigationList<Int>("Navigation")
        list.frame = CGRect(x: 0, y: 0, width: 260, height: 200)
        var project = NavigationItem(2, "Project", symbol: "folder.fill", height: 31)
        project.indentation = 14
        project.expanded = true
        project.detail = "2h"
        project.indicator = "circle.fill"
        let items = [
            NavigationItem(0, "Toolbar Buttons", symbol: "circle.grid.2x2"),
            NavigationItem(1, "Enabled", height: 29),
            project,
        ]
        list.apply(items, selected: 0)
        list.layoutSubtreeIfNeeded()
        for item in items {
            let row = try #require(list.row(for: item.id))
            let center = row.highlight.frame.midY
            let labels = row.subviews.compactMap { $0 as? NSTextField }
            let title = try #require(labels.first { $0.stringValue == item.title })
            #expect(title.frame.midY == center)
            if !item.detail.isEmpty {
                let detail = try #require(labels.first { $0.stringValue == item.detail })
                #expect(detail.frame.midY == center)
            }
            for image in row.subviews.compactMap({ $0 as? NSImageView }) where !image.isHidden {
                #expect(image.frame.midY == center)
            }
        }
    }
}
