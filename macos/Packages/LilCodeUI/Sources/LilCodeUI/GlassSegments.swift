import AppKit

extension ToolbarSegments {
    /// Keep AppKit's segment tracking, help and accessibility. Outside a
    /// toolbar, the standard segmented bezel is opaque even on macOS 26.
    public func glassView() -> NSView {
        guard #available(macOS 26, *) else { return self }
        borderShape = .capsule
        cell?.isBordered = false
        let glass = NSGlassEffectView(frame: bounds)
        glass.cornerRadius = bounds.height / 2
        // NSGlassEffectView sizes its content using alignment insets.
        // Give the native control an exact hit frame inside a plain view.
        let contents = NSView(frame: bounds)
        frame = contents.bounds
        autoresizingMask = [.width, .height]
        if let divider { contents.addSubview(divider) }
        contents.addSubview(feedback)
        contents.addSubview(self)
        glass.contentView = contents
        self.glass = glass
        updateFeedback()
        return glass
    }

    func updateGlass(enabled: Bool, pressed: Bool) {
        guard let glass else { return }
        #if compiler(>=6.4)
            if #available(macOS 27, *), let effect = glass as? NSGlassEffectView {
                if effect.effectIsInteractive != enabled { effect.effectIsInteractive = enabled }
                // AppKit moves the shared surface. Only lift the active highlight.
                lift(feedback, by: 1.08, pressed: pressed)
                return
            }
        #endif
        // On macOS 26 the material itself has no interactive mode.
        lift(glass, by: 1.055, pressed: pressed)
    }

    /// A presentation-only spring keeps the hit regions and toolbar layout fixed.
    private func lift(_ view: NSView, by scale: CGFloat, pressed: Bool) {
        guard let layer = view.layer else { return }
        let key = "toolbar.press"
        let held = layer.animation(forKey: key)?.isRemovedOnCompletion == false
        guard held != pressed else { return }
        guard FrameClock.canAnimate(self) else {
            layer.removeAnimation(forKey: key)
            return
        }
        var raised = CATransform3DMakeScale(scale, scale, 1)
        raised.m41 = layer.bounds.width * (0.5 - layer.anchorPoint.x) * (1 - scale)
        raised.m42 = layer.bounds.height * (0.5 - layer.anchorPoint.y) * (1 - scale)
        let spring = CASpringAnimation(keyPath: "transform")
        spring.fromValue = pressed ? (layer.presentation()?.transform ?? CATransform3DIdentity) : raised
        spring.toValue = pressed ? raised : CATransform3DIdentity
        spring.stiffness = 540
        spring.damping = pressed ? 34 : 24
        spring.duration = spring.settlingDuration
        spring.fillMode = .forwards
        spring.isRemovedOnCompletion = !pressed
        layer.add(spring, forKey: key)
    }
}
