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
    var firstClippedPresentation: Double?
    var gapIntoResizeMS: Double?
    var surfaceHeightPixels: Int?
    var mainBusyMS: Double?
    var longestGapWithin50MS: Double?

    mutating func measure(mainWork: [MainWork], edits: [InputRecord], frames: [DrawableRecord]) {
        edit = edits.first { $0.actualUTF16 == editorUTF16 }?.sequence
        mainBusyMS = mainWork.first { $0.start <= start && $0.finish >= configured }?.ms
        // A clip can change one refresh before a strip at the new size arrives.
        // Keep both observations. The cost of the transition is the gap from
        // the preceding presented frame, even if it straddles a window edge.
        let candidates = frames.drop { ($0.sampled ?? $0.callback) < start }
        firstClippedPresentation = candidates.first { $0.viewportHeight == after }?.presented
        if let index = candidates.firstIndex(where: {
            $0.viewportHeight == after && ($0.preparedHeight ?? after) == after
        }) {
            let first = frames[index]
            onscreen = first.presented
            surfaceHeightPixels = first.surfaceHeightPixels
            if index > frames.startIndex, let time = first.presented,
                let prior = frames[index - 1].presented
            {
                gapIntoResizeMS = (time - prior) * 1000
            }
        }
        let times = frames.compactMap(\.presented)
        longestGapWithin50MS = zip(times, times.dropFirst()).compactMap { a, b -> Double? in
            guard a <= start + 0.05, b >= start - 0.05 else { return nil }
            return (b - a) * 1000
        }.max()
    }
}
