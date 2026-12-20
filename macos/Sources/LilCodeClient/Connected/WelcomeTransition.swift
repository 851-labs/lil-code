import AppKit

/// Only the presentation layer moves. The real field editor is already
/// focused and accepts the first keystroke throughout the transition.
package enum WelcomeTransition {
    @MainActor package static func reveal(_ content: NSView) {
        guard !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion else { return }
        content.layoutSubtreeIfNeeded()
        let view = (content as? Content)?.composer ?? content
        guard let layer = view.layer else { return }
        let lift = CABasicAnimation(keyPath: "transform.translation.y")
        lift.fromValue = view.isFlipped ? 8 : -8
        lift.toValue = 0
        let fade = CABasicAnimation(keyPath: "opacity")
        fade.fromValue = 0.65
        fade.toValue = 1
        let entrance = CAAnimationGroup()
        entrance.animations = [lift, fade]
        entrance.duration = 0.22
        entrance.timingFunction = CAMediaTimingFunction(controlPoints: 0.15, 0.82, 0.24, 1.0)
        layer.add(entrance, forKey: "welcome")
    }
}
