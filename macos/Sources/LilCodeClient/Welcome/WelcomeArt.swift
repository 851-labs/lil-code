import AppKit

final class WelcomeArt: NSView {
    private var presented = false
    private var preparing = false
    private var unavailable = false
    private var openingCaret: CGFloat = 0
    private(set) var motion = HeroMotion()
    private var surface: HeroPresentation?
    private var link: CADisplayLink?
    private var dark: Bool { effectiveAppearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua }

    override init(frame: NSRect) {
        super.init(frame: frame)
        wantsLayer = true
        setAccessibilityElement(false)
    }
    required init?(coder: NSCoder) { nil }

    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    func animateIn(reduceMotion: Bool = NSWorkspace.shared.accessibilityDisplayShouldReduceMotion) {
        guard !presented else { return }
        presented = true
        if !reduceMotion { motion.begin(at: CACurrentMediaTime()) }
        refresh()
    }

    func connect(_ active: Bool, reduceMotion: Bool = NSWorkspace.shared.accessibilityDisplayShouldReduceMotion) {
        guard presented, !reduceMotion else { return }
        motion.connect(active, at: CACurrentMediaTime())
        refresh()
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        let center = NotificationCenter.default
        center.removeObserver(self)
        NSWorkspace.shared.notificationCenter.removeObserver(self)
        stop()
        guard let window else { return }
        for name in [
            NSWindow.didChangeOcclusionStateNotification, NSWindow.didBecomeKeyNotification,
            NSWindow.didResignKeyNotification, NSWindow.didChangeScreenNotification,
        ] {
            center.addObserver(self, selector: #selector(refresh), name: name, object: window)
        }
        center.addObserver(self, selector: #selector(pause), name: NSWindow.willCloseNotification, object: window)
        center.addObserver(
            self, selector: #selector(refresh), name: .NSProcessInfoPowerStateDidChange, object: nil)
        for name in [NSApplication.didBecomeActiveNotification, NSApplication.didResignActiveNotification] {
            center.addObserver(self, selector: #selector(refresh), name: name, object: NSApp)
        }
        if let clip = enclosingScrollView?.contentView {
            center.addObserver(
                self, selector: #selector(refresh), name: NSView.boundsDidChangeNotification, object: clip)
        }
        NSWorkspace.shared.notificationCenter.addObserver(
            self, selector: #selector(refresh),
            name: NSWorkspace.accessibilityDisplayOptionsDidChangeNotification, object: nil)
        refresh()
    }

    override func viewDidHide() {
        super.viewDidHide()
        pause()
    }

    override func viewDidUnhide() {
        super.viewDidUnhide()
        refresh()
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        stop()
        refresh()
    }

    override func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        stop()
        refresh()
    }

    private var visible: Bool {
        guard let window else { return false }
        // The composer takes key focus as soon as the user chooses an account.
        // The click-through welcome stays above that editor for the caret turn.
        let handingOff = window.ignoresMouseEvents && motion.departing
        return window.isVisible && (window.isKeyWindow || handingOff) && NSApp.isActive
            && window.occlusionState.contains(.visible) && !isHiddenOrHasHiddenAncestor && !visibleRect.isEmpty
    }

    @objc private func refresh() {
        guard presented, visible, let window else {
            pause()
            return
        }
        let time = CACurrentMediaTime()
        if NSWorkspace.shared.accessibilityDisplayShouldReduceMotion {
            motion = HeroMotion()
            openingCaret = 0
        }
        guard let artwork = WelcomeView.prepared else {
            if !preparing && !unavailable {
                preparing = true
                Task { [weak self] in
                    do { try await WelcomeView.prepareArtwork() } catch { self?.unavailable = true }
                    self?.preparing = false
                    self?.needsDisplay = true
                    self?.refresh()
                }
            }
            if motion.turning(at: time) { startClock(window) } else { pause() }
            return
        }
        if !motion.moving(at: time) {
            if motion.frame(at: time, dark: dark).caret == 0 {
                if surface != nil || link != nil { stop() }
                return
            }
            if surface != nil && link == nil { return }
        }
        if surface == nil {
            let presentation = HeroPresentation(
                renderer: artwork.renderer, bounds: bounds, scale: window.backingScaleFactor)
            surface = presentation
            layer?.addSublayer(presentation.layer)
            let fade = CABasicAnimation(keyPath: "opacity")
            fade.fromValue = 0
            fade.toValue = 1
            fade.duration = 0.1
            presentation.layer.add(fade, forKey: "opening")
        }
        startClock(window)
    }

    private func startClock(_ window: NSWindow) {
        if link == nil {
            let timer = displayLink(target: self, selector: #selector(tick(_:)))
            timer.add(to: .main, forMode: .common)
            link = timer
        }
        link?.preferredFrameRateRange = Self.frameRate(
            maximum: window.screen?.maximumFramesPerSecond ?? 60,
            lowPower: ProcessInfo.processInfo.isLowPowerModeEnabled)
    }

    static func frameRate(maximum: Int, lowPower: Bool) -> CAFrameRateRange {
        let rate = Float(max(1, min(lowPower ? 60 : 120, maximum)))
        return CAFrameRateRange(minimum: min(lowPower ? 30 : 60, rate), maximum: rate, preferred: rate)
    }

    @objc private func tick(_ timer: CADisplayLink) {
        guard visible else {
            pause()
            return
        }
        let time = timer.targetTimestamp
        let frame = motion.frame(at: time, dark: dark)
        guard let surface else {
            // A subscription can be selected before Metal finishes compiling.
            openingCaret = CGFloat(frame.caret)
            needsDisplay = true
            if !motion.turning(at: time) { pause() }
            return
        }
        if !motion.moving(at: time) {
            if frame.caret == 0 { stop() } else if surface.submit(frame) { pause() }
        } else {
            _ = surface.submit(frame)
        }
    }

    @objc private func pause() {
        link?.invalidate()
        link = nil
    }

    private func stop() {
        pause()
        surface?.layer.removeFromSuperlayer()
        surface = nil
        needsDisplay = true
    }

    override func draw(_ dirtyRect: NSRect) {
        if let artwork = WelcomeView.prepared, surface == nil {
            NSGraphicsContext.current?.cgContext.draw(dark ? artwork.dark : artwork.light, in: bounds)
        } else {
            drawOpening(dark: dark, caret: openingCaret)
        }
    }
}
