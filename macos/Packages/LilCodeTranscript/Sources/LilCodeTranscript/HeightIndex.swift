import Foundation

/// Prefix sums with point updates. Exactly the same lookup works at the block
/// level and inside a body whose logical lines don't all have the same height.
struct HeightIndex {
    private var values: [CGFloat]
    private var tree: [CGFloat]

    init(_ values: [CGFloat]) {
        self.values = values
        tree = [0] + values
        for i in 1..<tree.count {
            let parent = i + (i & -i)
            if parent < tree.count { tree[parent] += tree[i] }
        }
    }

    var count: Int { values.count }
    var total: CGFloat { offset(count) }

    subscript(index: Int) -> CGFloat {
        get { values[index] }
        set {
            let delta = newValue - values[index]
            guard delta != 0 else { return }
            values[index] = newValue
            var i = index + 1
            while i < tree.count {
                tree[i] += delta
                i += i & -i
            }
        }
    }

    /// No prefix sum at or below the retained count includes a removed value.
    mutating func truncate(to count: Int) {
        values.removeSubrange(count...)
        tree.removeSubrange((count + 1)...)
    }

    mutating func append(_ value: CGFloat) {
        let i = count + 1
        let left = i - (i & -i)
        let prior = left == count ? 0 : offset(count) - offset(left)
        values.append(value)
        tree.append(prior + value)
    }

    func offset(_ index: Int) -> CGFloat {
        var i = index
        var result: CGFloat = 0
        while i > 0 {
            result += tree[i]
            i -= i & -i
        }
        return result
    }

    /// Half-open intervals. The end sentinel is count, including for an empty list.
    func index(at y: CGFloat) -> Int {
        if y < 0 || count == 0 { return 0 }
        var bit = 1 << (Int.bitWidth - count.leadingZeroBitCount - 1)
        var i = 0
        var rest = y
        while bit > 0 {
            let next = i + bit
            if next <= count, tree[next] <= rest {
                rest -= tree[next]
                i = next
            }
            bit >>= 1
        }
        return i
    }
}
