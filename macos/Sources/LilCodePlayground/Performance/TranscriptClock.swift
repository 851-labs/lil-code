import AppKit
import LilCodeTranscript
@preconcurrency import QuartzCore

/// The display link and encoder can keep moving the current strip while
/// AppKit commits a new editor height. All view access stays on the main actor.
final class TranscriptClock: NSObject, @unchecked Sendable {
    struct Scene: Sendable {
        let value: PreparedTranscript
        let viewport: CGSize
        let manualTop: CGFloat
        let visible: Bool
        let trace: PresentationTrace?
    }

    private struct Pulse: Sendable {
        let callback: Double
        let target: Double
        let scheduled: Double
        let depth: Int
    }

    let surface = CAMetalLayer()
    let gpu: TranscriptGPU
    private let queue = DispatchQueue(label: "playground.transcript.encode", qos: .userInteractive)
    private let clockDone = DispatchGroup()
    private var link: CADisplayLink!
    // The lock only protects the current scene, motion and scheduling state.
    // No view operations, drawable waits or GPU work under the lock.
    private let lock = NSLock()
    private var loop: CFRunLoop?
    private var stopped = false
    private var dirty = false
    private var current: Scene?
    private var position: CGFloat?
    private var motion = ScrollMotion()
    private var pending = 0
    static let limit = 3
    var top: CGFloat? { lock.withLock { position } }

    @MainActor init(canvas: TranscriptCanvas) throws {
        gpu = try TranscriptGPU()
        super.init()
        surface.device = gpu.device
        surface.pixelFormat = .bgra8Unorm
        surface.colorspace = CGColorSpace(name: CGColorSpace.sRGB)
        surface.isOpaque = true
        surface.framebufferOnly = true
        surface.displaySyncEnabled = true
        surface.presentsWithTransaction = false
        surface.maximumDrawableCount = 2
        link = canvas.displayLink(target: self, selector: #selector(tick(_:)))
        clockDone.enter()
        let thread = Thread { [self] in
            defer { clockDone.leave() }
            let run = CFRunLoopGetCurrent()!
            link.add(to: .current, forMode: .common)
            let finished = lock.withLock {
                self.loop = run
                return self.stopped
            }
            if !finished { CFRunLoopRun() }
            link.invalidate()
        }
        thread.qualityOfService = .userInteractive
        thread.name = "Transcript display"
        thread.start()
    }

    @MainActor func rate(_ hz: Float) {
        link.preferredFrameRateRange = CAFrameRateRange(minimum: hz, maximum: hz, preferred: hz)
    }

    @MainActor func setMotion(epoch: Double?) {
        lock.withLock {
            motion = ScrollMotion()
            motion.epoch = epoch
            position = nil
        }
    }

    @MainActor func request(_ scene: Scene) {
        lock.withLock {
            guard !stopped else { return }
            current = scene
            dirty = true
            if link.isPaused { link.isPaused = false }
        }
    }

    func stop() {
        let run = lock.withLock {
            stopped = true
            current = nil
            return loop
        }
        if let run {
            let end: @Sendable () -> Void = { CFRunLoopStop(CFRunLoopGetCurrent()) }
            CFRunLoopPerformBlock(run, CFRunLoopMode.defaultMode.rawValue, end)
            CFRunLoopWakeUp(run)
        }
    }

    /// Used after stopping the opt-in measurement only.
    @MainActor func drain() {
        clockDone.wait()
        queue.sync {}
    }

    @objc private func tick(_ link: CADisplayLink) {
        let entry = CACurrentMediaTime()
        let target = link.targetTimestamp
        // A request only reserves a refresh. Never queue old bitmaps or
        // playback positions. Sample once a real drawable becomes available.
        var refused: Scene?
        let depth = lock.withLock {
            guard !stopped, let current, dirty || motion.epoch != nil else {
                link.isPaused = true
                return 0
            }
            guard pending < Self.limit else {
                refused = current
                return 0
            }
            dirty = false
            pending += 1
            return pending
        }
        guard depth > 0 else {
            if let scene = refused, let trace = scene.trace {
                let i = trace.begin(
                    scene.value, top: scene.manualTop, viewport: scene.viewport, callback: entry,
                    target: target, visible: scene.visible)
                trace.edit(i) {
                    $0.skipped = "encoder busy"
                    $0.scheduled = CACurrentMediaTime()
                }
            }
            return
        }
        let delay = min(0.004, max(0, target - entry) * 0.5)
        let pulse = Pulse(callback: entry, target: target, scheduled: CACurrentMediaTime(), depth: depth)
        queue.asyncAfter(deadline: .now() + delay) { [self] in
            defer { lock.withLock { pending -= 1 } }
            autoreleasepool { draw(pulse) }
        }
    }

    private func draw(_ pulse: Pulse) {
        guard !lock.withLock({ stopped }) else { return }
        let acquiring = CACurrentMediaTime()
        let drawable = surface.nextDrawable()
        let sampled = CACurrentMediaTime()
        let sample: (Scene, CGFloat)? = lock.withLock {
            guard let scene = current else { return nil }
            let top = motion.position(
                frame: scene.value.frame, manual: scene.manualTop, target: pulse.target,
                clipHeight: scene.viewport.height)
            if drawable == nil { dirty = true } else { position = top }
            return (scene, top)
        }
        guard let (scene, top) = sample else { return }
        let trace = scene.trace
        let index =
            trace?.begin(
                scene.value, top: top, viewport: scene.viewport, callback: pulse.callback, target: pulse.target,
                visible: scene.visible) ?? 0
        do {
            if let drawable, let staged = scene.value.texture {
                try gpu.encode(
                    scene.value.frame, texture: staged, top: top, drawable: drawable,
                    trace: trace, index: index)
            } else {
                trace?.edit(index) { $0.skipped = "no drawable" }
            }
        } catch {
            trace?.edit(index) {
                $0.skipped = "encoder error"
                $0.gpuError = true
            }
        }
        trace?.edit(index) {
            $0.scheduled = pulse.scheduled
            $0.pending = pulse.depth
            $0.acquiring = acquiring
            $0.sampled = sampled
            $0.encoded = CACurrentMediaTime()
        }
    }
}
