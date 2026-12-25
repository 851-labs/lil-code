import AppKit
import Testing

@testable import MisoMacUI

@MainActor
struct NavigationLayoutTests {
    typealias Item = NavigationItem<Int>
    typealias Layout = NavigationLayout<Int>

    @Test func disclosureReversesFromTheLastDisplayedPixel() throws {
        var layout = Layout()
        let items = (0...4).map { Item($0, "Row \($0)") }
        let collapsed = [items[0], items[4]]
        layout.set(items, animated: false)
        let original = layout.slots.map(\.key)
        layout.set(collapsed, animated: true)
        layout.advance(0.6)
        let positions = layout.slots.map(\.origin)
        let visible = layout.slots.map(\.current)
        #expect(layout.slots[3].retiring)
        #expect(layout.slots[4].origin > 27 && layout.slots[4].origin < 108)
        layout.set(items, animated: true)
        #expect(layout.slots.map(\.key) == original)
        #expect(layout.slots.map(\.origin) == positions)
        #expect(layout.slots.map(\.current) == visible)
        layout.advance(1)
        #expect(layout.height == 135)
        #expect(layout.visible(.init(x: 0, y: 27, width: 260, height: 54)) == 1..<3)
    }

    @Test func rapidMovesAndPropertyChangesPreserveAllVisibleSlots() throws {
        var layout = Layout()
        let items = (0..<40).map { Item($0, "Row \($0)") }
        layout.set(items, animated: false)
        for iteration in 0..<100 {
            let old = layout.slots.filter { $0.current.height > 0 }
            var next = items
            if iteration.isMultiple(of: 2) {
                var pinned = next.remove(at: 12)
                pinned.height = 41
                pinned.subtitle = "Details"
                next.insert(pinned, at: 0)
            }
            if iteration.isMultiple(of: 3) { next.removeSubrange(2...11) }
            if iteration.isMultiple(of: 4) { next[1].indentation = 8 }
            layout.set(next, animated: true)
            let visible = layout.slots.filter { $0.current.height > 0 }
            #expect(visible.map(\.key) == old.map(\.key))
            #expect(visible.map(\.current) == old.map(\.current))
            #expect(visible.map(\.origin) == old.map(\.origin))
            layout.advance(0.2)
            #expect(layout.index.count == next.count)
            #expect(layout.slots.count <= 42)
            #expect(layout.slots.filter { !$0.retiring }.map(\.item.id) == next.map(\.id))
        }
        layout.set(items, animated: true)
        layout.advance(1)
        #expect(layout.slots.map(\.item) == items)
        #expect(layout.index.count == items.count)
        #expect(layout.height == CGFloat(items.count) * 27)
    }

    @Test func regroupingKeepsAMaximalOrderedSetAndFinishesCleanly() {
        var layout = Layout()
        let ids = Array(0..<257)
        let history = ids.map { Item($0, "Chat \($0)") }
        layout.set(history, animated: false)
        // Alternating a flat list, uneven groups and reversals used to
        // exercise the worst case of the general-purpose sequence diff.
        for count in [3, 19, 2, 31, 1] {
            let sorted = ids.sorted { ($0 % count, $0) < ($1 % count, $1) }
            let next = sorted.map { history[$0] }
            let before = layout.slots.map(\.item.id)
            let shared = before.count - sorted.difference(from: before).removals.count
            let oldKeys = Set(layout.slots.map(\.key))
            layout.set(next, animated: true)
            let active = layout.slots.filter { !$0.retiring }
            #expect(active.map(\.item) == next)
            #expect(active.filter { oldKeys.contains($0.key) }.count == shared)
            layout.advance(0.5)
            #expect(layout.slots.map(\.origin) == layout.slots.map(\.origin).sorted())
            layout.advance(1)
            #expect(layout.slots.map(\.item) == next)
            #expect(layout.index.count == next.count)
        }
        layout.set([], animated: true)
        layout.advance(1)
        #expect(layout.slots.isEmpty && layout.index.isEmpty)
    }
}
