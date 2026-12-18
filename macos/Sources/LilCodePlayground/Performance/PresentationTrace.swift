import Foundation
import LilCodeTranscript
import QuartzCore

/// All timestamps are in the Core Animation host time domain. A nil presentation
/// means the callback never arrived. A zero is retained as a dropped drawable.
struct DrawableRecord: Codable, Sendable {
    let sequence: Int
    let revision: Int
    let received: Double?
    let rendered: Double
    let callback: Double
    let target: Double
    let viewportWidth: Double
    let viewportHeight: Double
    let scrollY: Double
    let stripY: Double
    let liveLineY: Double?
    let liveLineHeight: Double?
    let visibleContent: [String]
    let occluded: Bool
    var preparedHeight: Double?
    var scheduled: Double?
    var sampled: Double?
    var surfaceWidthPixels: Int?
    var surfaceHeightPixels: Int?
    var pending: Int?
    var acquiring: Double?
    var encoded: Double?
    var committed: Double?
    var presented: Double?
    var gpuMS: Double?
    var gpuError = false
    var skipped: String?
    var inkSample: UInt64?

    var tailVisible: Bool {
        guard let y = liveLineY, let h = liveLineHeight else { return false }
        return y >= 0 && h > 0 && y + h <= viewportHeight
    }
}

final class PresentationTrace: @unchecked Sendable {
    private let lock = NSLock()
    private var records = [DrawableRecord]()
    private var inflight = 0
    private var peak = 0

    init(capacity: Int) { records.reserveCapacity(capacity) }

    func begin(
        _ value: PreparedTranscript, top: CGFloat, viewport: CGSize, callback: Double, target: Double,
        visible: Bool
    ) -> Int {
        let frame = value.frame
        let view = CGRect(origin: CGPoint(x: 0, y: top), size: viewport)
        let kinds = Set(frame.blocks.lazy.filter { $0.rect.intersects(view) }.map { $0.kind.rawValue }).sorted()
        return lock.withLock {
            let index = records.count
            records.append(
                DrawableRecord(
                    sequence: index, revision: value.revision, received: value.receipt?.received,
                    rendered: value.record.finished, callback: callback, target: target,
                    viewportWidth: viewport.width,
                    viewportHeight: viewport.height, scrollY: top, stripY: top - frame.origin,
                    liveLineY: frame.liveInk.map { Double($0.minY - top) },
                    liveLineHeight: frame.liveInk.map { Double($0.height) },
                    visibleContent: kinds, occluded: !visible, preparedHeight: frame.viewport.height))
            return index
        }
    }

    func edit(_ index: Int, _ body: (inout DrawableRecord) -> Void) {
        lock.withLock { body(&records[index]) }
    }
    func committed(_ index: Int, ink: UInt64?) {
        lock.withLock {
            records[index].committed = CACurrentMediaTime()
            records[index].inkSample = ink
            inflight += 1
            peak = max(peak, inflight)
        }
    }
    func presented(_ index: Int, time: Double) {
        lock.withLock {
            records[index].presented = time
            inflight -= 1
        }
    }
    func snapshot() -> (records: [DrawableRecord], peak: Int) {
        lock.withLock { (records, peak) }
    }
}

/// Automatic movement is the same optional interaction in both the gallery
/// and the timed run. It scrolls the one actual document inside its prepared
/// strip. Trailing tools allow the newest text to stay in sight at both ends.
struct ScrollMotion {
    var epoch: Double?
    private var previousTime = 0.0
    private var previousTop: CGFloat?

    mutating func position(frame: TranscriptFrame, manual: CGFloat, target: Double, clipHeight: CGFloat? = nil)
        -> CGFloat
    {
        guard let epoch, frame.following, let ink = frame.liveInk else {
            previousTop = nil
            return manual
        }
        let height = min(clipHeight ?? frame.viewport.height, frame.viewport.height)
        let floorY = max(frame.origin, ink.maxY + 5 - height)
        let room = max(0, frame.top - floorY)
        let travel = min(174, room * 0.79)
        let phase = max(0, target - epoch) * 10.5
        let desired = frame.top - travel * (1 - cos(phase)) / 2
        let interval = min(0.1, max(0, target - previousTime))
        let previous = previousTop ?? desired
        let interpolated = previous + (desired - previous) * (1 - exp(-interval * 42))
        previousTime = target
        let position = min(frame.upperLimit, max(floorY, interpolated))
        previousTop = position
        return position
    }
}
