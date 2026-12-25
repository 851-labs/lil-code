import AppKit
import MisoMacUI

/// A transient action belongs to the live phase, separate from the immutable transcript.
package final class TurnFooter: Surface {
    private let group = NSBox()
    private let spinner = NSProgressIndicator()
    private let symbol = NSImageView()
    private let heading = NSTextField(labelWithString: "")
    private let detail = NSTextField(labelWithString: "")
    private let folder = NSTextField(labelWithString: "")
    let primary = ActionButton("", "Allow once", role: .primary, size: .large)
    let secondary = ActionButton("", "Decline", role: .destructive, size: .large)
    private var phase = Phase.idle
    package var onDecision: (Approval, Bool) -> Void = { _, _ in }
    package var onRetry: () -> Void = {}

    package init() {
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
        primary.invoke = { [weak self] in self?.accept() }
        secondary.invoke = { [weak self] in self?.decline() }
        add(group, spinner, symbol, heading, detail, folder, primary, secondary)
    }
    required init?(coder: NSCoder) { nil }

    private func accept() {
        guard primary.isEnabled else { return }
        switch phase {
        case .waiting(let request): onDecision(request, true)
        case .failed: onRetry()
        default: break
        }
    }

    private func decline() {
        if secondary.isEnabled, case .waiting(let request) = phase { onDecision(request, false) }
    }

    package func show(_ phase: Phase, agent: String, available: Bool = true) {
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
            let review = request.serverID != nil
            primary.caption(review ? "Review and Allow…" : "Allow once")
            secondary.caption(review ? "Review and Decline…" : "Decline")
            primary.toolTip = available ? primary.title : "Connect the account first"
            secondary.toolTip = secondary.isEnabled ? secondary.title : "Connect the account first"
        case .failed(let message):
            symbol.image = NSImage(systemSymbolName: "exclamationmark.triangle", accessibilityDescription: nil)
            heading.stringValue = "Turn failed"
            detail.stringValue = message
            primary.caption("Retry")
            primary.toolTip = available ? "Retry this turn" : "Retry unavailable in this window"
        }
        heading.toolTip = heading.stringValue
        detail.toolTip = detail.stringValue
        folder.toolTip = folder.stringValue
        needsLayout = true
        if changed { fadeIn() }
    }

    private var primaryWidth: CGFloat { max(80, primary.fitted) }
    private var secondaryWidth: CGFloat { max(80, secondary.fitted) }
    private var buttonHeight: CGFloat { max(primary.fittingSize.height, secondary.fittingSize.height) }

    private func stacksButtons(at width: CGFloat) -> Bool {
        !secondary.isHidden && primaryWidth + secondaryWidth + 38 > width
    }

    package func height(for width: CGFloat) -> CGFloat {
        switch phase {
        case .idle: 0
        case .streaming: 28
        case .waiting: 144 + (stacksButtons(at: width) ? buttonHeight + 8 : 0)
        case .failed: 118
        }
    }

    package override func layout() {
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
            let h = buttonHeight
            let y = bounds.height - h - 15
            if stacksButtons(at: w) {
                primary.place(15, y, w - 30, h)
                secondary.place(15, y - h - 8, w - 30, h)
            } else {
                primary.place(w - 15 - primaryWidth, y, primaryWidth, h)
                secondary.place(primary.frame.minX - 8 - secondaryWidth, y, secondaryWidth, h)
            }
        }
    }
}
