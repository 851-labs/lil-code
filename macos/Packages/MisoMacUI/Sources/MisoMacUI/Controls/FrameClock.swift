import AppKit

@MainActor protocol FrameReceiver: AnyObject {
    func advance(to time: CFTimeInterval, reduceMotion: Bool)
}

@MainActor final class FrameClock: NSObject {
    private weak var receiver: (any FrameReceiver)?
    private var link: CADisplayLink?

    static func canAnimate(_ view: NSView) -> Bool {
        view.window?.isVisible == true && !view.inLiveResize
            && !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
    }

    static func easeOut(_ t: Double) -> CGFloat {
        1 - pow(1 - min(1, max(0, t)), 3)
    }

    func start(in view: NSView, receiver: any FrameReceiver) {
        guard link == nil else { return }
        self.receiver = receiver
        let timer = view.displayLink(target: self, selector: #selector(tick(_:)))
        timer.add(to: .main, forMode: .common)
        link = timer
    }

    @objc private func tick(_ timer: CADisplayLink) {
        guard let receiver else {
            stop()
            return
        }
        receiver.advance(
            to: timer.targetTimestamp, reduceMotion: NSWorkspace.shared.accessibilityDisplayShouldReduceMotion)
    }

    func stop() {
        link?.invalidate()
        link = nil
        receiver = nil
    }
}
