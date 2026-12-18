import Foundation

/// Track actual AppKit wrapping and the first matching transcript presentation.
/// The duration of the AppKit layout callback alone omits end-of-turn work.
struct ViewportResize: Codable, Sendable {
    let start: Double
    let editorPlaced: Double
    let canvasPlaced: Double
    let configured: Double
    let before: CGFloat
    let after: CGFloat
    let editorHeight: CGFloat
    let editorUTF16: Int
    var edit: Int?
    var onscreen: Double?
    var surfaceHeightPixels: Int?
    var mainBusyMS: Double?
    var longestGapWithin50MS: Double?

    mutating func measure(mainWork: [MainWork], edits: [InputRecord], frames: [DrawableRecord]) {
        edit = edits.first { $0.actualUTF16 == editorUTF16 }?.sequence
        mainBusyMS = mainWork.first { $0.start <= start && $0.finish >= configured }?.ms
        let first = frames.first { $0.viewportHeight == after && ($0.sampled ?? $0.callback) >= start }
        onscreen = first?.presented
        surfaceHeightPixels = first?.surfaceHeightPixels
        let nearby = frames.compactMap(\.presented).filter { abs($0 - start) <= 0.05 }
        longestGapWithin50MS = Timing.gaps(nearby).max()
    }
}
