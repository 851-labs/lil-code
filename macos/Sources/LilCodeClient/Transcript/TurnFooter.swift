import AppKit
import LilCodeUI

/// A transient action belongs to the live phase, separate from the immutable transcript.
final class TurnFooter: Surface {
    private let group = NSBox()
    private let spinner = NSProgressIndicator()
    private let symbol = NSImageView()
    private let heading = NSTextField(labelWithString: "")
    private let detail = NSTextField(labelWithString: "")
    private let folder = NSTextField(labelWithString: "")
    let primary = NSButton(title: "Allow once", target: nil, action: nil)
    let secondary = NSButton(title: "Decline", target: nil, action: nil)
    private var phase = Phase.idle
    var onDecision: (Approval, Bool) -> Void = { _, _ in }
    var onRetry: () -> Void = {}

    init() {
        super.init()
        group.titlePosition = .noTitle
        spinner.style = .spinning
        spinner.controlSize = .small
        spinner.isIndeterminate = true
        spinner.isDisplayedWhenStopped = false
        spinner.setAccessibilityLabel("Working")
        symbol.setAccessibilityElement(false)
        heading.lineBreakMode = .byTruncatingTail
        detail.lineBreakMode = .byTruncatingTail
        folder.lineBreakMode = .byTruncatingMiddle
        folder.font = .monospacedSystemFont(ofSize: NSFont.smallSystemFontSize, weight: .regular)
        folder.textColor = .secondaryLabelColor
        primary.target = self
        primary.action = #selector(accept)
        secondary.target = self
        secondary.action = #selector(decline)
        secondary.toolTip = "Decline this edit"
        add(group, spinner, symbol, heading, detail, folder, primary, secondary)
    }
    required init?(coder: NSCoder) { nil }

    @objc private func accept() {
        guard primary.isEnabled else { return }
        switch phase {
        case .waiting(let request): onDecision(request, true)
        case .failed: onRetry()
        default: break
        }
    }

    @objc private func decline() {
        if secondary.isEnabled, case .waiting(let request) = phase { onDecision(request, false) }
    }

    func show(_ phase: Phase, agent: String, available: Bool = true) {
        let changed = phase != self.phase
        self.phase = phase
        let running = phase == .streaming
        if changed {
            if running { spinner.startAnimation(nil) } else { spinner.stopAnimation(nil) }
        }
        isHidden = phase == .idle
        guard !isHidden else { return }
        group.isHidden = running
        symbol.isHidden = running
        detail.isHidden = running
        folder.isHidden = true
        secondary.isHidden = true
        primary.isHidden = running
        primary.isEnabled = available
        heading.textColor = running ? .secondaryLabelColor : .labelColor
        heading.font =
            running ? .systemFont(ofSize: NSFont.systemFontSize) : .preferredFont(forTextStyle: .headline)
        switch phase {
        case .idle: break
        case .streaming:
            heading.stringValue = "\(agent) is working…"
        case .waiting(let request):
            symbol.image = NSImage(systemSymbolName: "checkmark.shield", accessibilityDescription: nil)
            heading.stringValue = "\(agent) requests approval"
            detail.stringValue = request.action
            folder.stringValue = request.folder
            folder.isHidden = false
            secondary.isHidden = false
            secondary.isEnabled = request.serverID == nil || available
            primary.title = request.serverID == nil ? "Allow once" : "Review and Allow…"
            secondary.title = request.serverID == nil ? "Decline" : "Review and Decline…"
            primary.toolTip = available ? "Allow this edit once" : "Connect the account first"
        case .failed(let message):
            symbol.image = NSImage(systemSymbolName: "exclamationmark.triangle", accessibilityDescription: nil)
            heading.stringValue = "Turn failed"
            detail.stringValue = message
            primary.title = "Retry"
            primary.toolTip = available ? "Retry this turn" : "Connect the account first"
        }
        heading.toolTip = heading.stringValue
        detail.toolTip = detail.stringValue
        folder.toolTip = folder.stringValue
        needsLayout = true
        if changed { fadeIn() }
    }

    var height: CGFloat {
        switch phase {
        case .idle: 0
        case .streaming: 28
        case .waiting: 144
        case .failed: 118
        }
    }

    override func layout() {
        super.layout()
        let w = bounds.width
        if phase == .streaming {
            spinner.place(0, 6, 16, 16)
            heading.place(23, 6, w - 23, 18)
        } else {
            group.frame = bounds
            symbol.place(16, 14, 18, 18)
            heading.place(40, 14, w - 56, 20)
            detail.place(15, 43, w - 30, 20)
            folder.place(15, 68, w - 30, 18)
            let h = max(primary.fittingSize.height, secondary.fittingSize.height)
            let y = height - h - 15
            let primaryWidth = max(80, primary.fittingSize.width)
            let secondaryWidth = max(80, secondary.fittingSize.width)
            primary.place(w - 15 - primaryWidth, y, primaryWidth, h)
            secondary.place(primary.frame.minX - 8 - secondaryWidth, y, secondaryWidth, h)
        }
    }
}
