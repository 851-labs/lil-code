import Foundation

/// A prefix-sum tree for variable-height rows. Appending, revising a height
/// and locating a row by scroll position all take logarithmic time.
struct RowHeights {
    private var sums: [CGFloat] = [0]
    var count: Int { sums.count - 1 }
    var total: CGFloat { top(of: count) }

    mutating func append(_ height: CGFloat) {
        let node = sums.count
        let previous = node - (node & -node)
        sums.append(top(of: node - 1) - top(of: previous) + height)
    }

    mutating func set(_ height: CGFloat, at index: Int) {
        let delta = height - (top(of: index + 1) - top(of: index))
        guard delta != 0 else { return }
        var node = index + 1
        while node < sums.count {
            sums[node] += delta
            node += node & -node
        }
    }

    func top(of index: Int) -> CGFloat {
        var node = index
        var result: CGFloat = 0
        while node > 0 {
            result += sums[node]
            node -= node & -node
        }
        return result
    }

    /// Returns count beyond the last row.
    func index(at y: CGFloat) -> Int {
        guard count > 0 else { return 0 }
        var step = 1 << (Int.bitWidth - 1 - count.leadingZeroBitCount)
        var index = 0
        var remaining = y
        while step > 0 {
            let candidate = index + step
            if candidate <= count, sums[candidate] <= remaining {
                remaining -= sums[candidate]
                index = candidate
            }
            step >>= 1
        }
        return index
    }
}
