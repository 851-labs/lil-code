import AppKit

/// Both widths share an eased timeline so a compact window can swap panes
/// without squeezing the editor. A reversal starts at the last displayed frame.
@MainActor private struct PanelSlide {
    let from: CGPoint
    let to: CGPoint
    let start: CFTimeInterval
    let firstFrame: CFTimeInterval
    private var duration: CFTimeInterval {
        let distance = max(abs(to.x - from.x), abs(to.y - from.y))
        return max(0.10, 0.245 * min(1, distance / 240))
    }

    func value(at time: CFTimeInterval) -> CGPoint {
        let t = max(firstFrame, time - start) / duration
        if t <= 0 { return from }
        if t >= 1 { return to }
        let eased = FrameClock.easeOut(t)
        return CGPoint(x: from.x + (to.x - from.x) * eased, y: from.y + (to.y - from.y) * eased)
    }
}

@MainActor public final class PanelMotion: NSObject, FrameReceiver {
    private let clock = FrameClock()
    private var slide: PanelSlide?
    public private(set) var target = CGPoint.zero
    public private(set) var value = CGPoint.zero
    public var changed: () -> Void = {}
    public override init() { super.init() }

    public func move(to destination: CGPoint, in view: NSView, animated: Bool) {
        let animate = animated && FrameClock.canAnimate(view)
        if target == destination && (value == target || animate) { return }
        guard animate, value != destination else {
            target = destination
            finish()
            return
        }
        let rate = view.window?.screen?.maximumFramesPerSecond ?? 60
        beginSlide(to: destination, at: CACurrentMediaTime(), framesPerSecond: rate)
        clock.start(in: view, receiver: self)
    }

    // Keep the clock separate from AppKit scheduling so offscreen tests can
    // exercise a whole interrupted transition without ordering a window.
    func beginSlide(to destination: CGPoint, at time: CFTimeInterval, framesPerSecond: Int = 0) {
        // Commit the first frame with the click. Waiting for the display link
        // here would leave the old geometry in the click's transaction.
        let lead = framesPerSecond > 0 ? 1 / Double(max(60, framesPerSecond)) : 0
        target = destination
        slide = PanelSlide(from: value, to: target, start: time, firstFrame: lead)
        if lead > 0 { advance(to: time, reduceMotion: false) }
    }

    func advance(to time: CFTimeInterval, reduceMotion: Bool) {
        guard let slide, !reduceMotion else {
            finish()
            return
        }
        let next = slide.value(at: time)
        if next == target {
            finish()
        } else if value != next {
            value = next
            changed()
        }
    }

    public func finish() {
        clock.stop()
        slide = nil
        if value != target {
            value = target
            changed()
        }
    }
}
