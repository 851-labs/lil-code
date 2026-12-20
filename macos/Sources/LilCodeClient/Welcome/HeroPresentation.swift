import AppKit
import QuartzCore

/// Motion follows the display's timestamp rather than the number of delivered frames.
/// A connection can start or reverse at any point, even after the reveal has settled.
struct HeroMotion {
    private var start: CFTimeInterval?
    private var turn: (at: CFTimeInterval, from: Float, to: Float)?
    private let turnDuration = 0.18
    var departing: Bool { turn?.to == 1 }

    mutating func begin(at time: CFTimeInterval) { start = time }

    mutating func connect(_ active: Bool, at time: CFTimeInterval) {
        let target: Float = active ? 1 : 0
        guard target != (turn?.to ?? 0) else { return }
        turn = (time, caret(at: time), target)
    }

    private func caret(at time: CFTimeInterval) -> Float {
        guard let turn else { return 0 }
        let t = Float(min(1, max(0, (time - turn.at) / turnDuration)))
        return turn.from + (turn.to - turn.from) * t
    }

    func frame(at time: CFTimeInterval, dark: Bool) -> HeroFrame {
        let elapsed = start.map { max(0, Float(time - $0)) } ?? HeroFrame.duration
        return HeroFrame(seconds: min(elapsed, HeroFrame.duration), caret: caret(at: time), dark: dark)
    }

    func turning(at time: CFTimeInterval) -> Bool {
        guard let turn else { return false }
        return time < turn.at + turnDuration
    }

    func moving(at time: CFTimeInterval) -> Bool {
        if turning(at: time) { return true }
        guard !departing, let start else { return false }
        return Float(time - start) < HeroFrame.duration
    }
}

/// The main actor installs and sizes the layer. Only the serial encoder calls
/// nextDrawable(), which can wait for the display server. Never queue stale frames.
final class HeroPresentation: @unchecked Sendable {
    let layer = CAMetalLayer()
    private let renderer: HeroRenderer
    private let queue = DispatchQueue(label: "lil-code.welcome", qos: .userInteractive)
    private let slots = DispatchSemaphore(value: 2)

    @MainActor init(renderer: HeroRenderer, bounds: CGRect, scale: CGFloat) {
        self.renderer = renderer
        layer.device = renderer.device
        layer.colorspace = CGColorSpace(name: CGColorSpace.sRGB)
        layer.pixelFormat = .bgra8Unorm
        layer.frame = bounds
        layer.contentsScale = scale
        layer.drawableSize = CGSize(width: ceil(bounds.width * scale), height: ceil(bounds.height * scale))
        layer.isOpaque = false
        layer.framebufferOnly = true
        layer.displaySyncEnabled = true
        layer.maximumDrawableCount = 3
    }

    func submit(_ frame: HeroFrame) -> Bool {
        guard slots.wait(timeout: .now()) == .success else { return false }
        queue.async { [weak self, slots] in
            autoreleasepool {
                guard let self, let drawable = self.layer.nextDrawable(),
                    let command = try? self.renderer.encode(frame, into: drawable.texture)
                else {
                    slots.signal()
                    return
                }
                command.addCompletedHandler { _ in slots.signal() }
                command.present(drawable)
                command.commit()
            }
        }
        return true
    }
}
