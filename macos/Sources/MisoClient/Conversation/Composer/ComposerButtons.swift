import AppKit
import MisoMacUI

/// The same controls work in the composer and on an isolated component page.
extension ActionButton {
    package func renderPrimary(_ state: ComposerPrimary, send: @escaping () -> Void, stop: @escaping () -> Void) {
        switch state {
        case .send(let enabled):
            icon = "arrow.up"
            isEnabled = enabled
            toolTip = "Send  " + Shortcut.send.description
            setAccessibilityLabel("Send")
            invoke = send
        case .stop(let enabled):
            icon = "stop.fill"
            isEnabled = enabled
            toolTip = Shortcut.stop.help("Stop")
            setAccessibilityLabel("Stop")
            invoke = stop
        case .waitingForApproval:
            icon = "arrow.up"
            isEnabled = false
            toolTip = "Respond to the pending request first"
            setAccessibilityLabel("Send")
            invoke = {}
        }
    }

    func renderNotice(_ value: ComposerNotice?) {
        isHidden = value == nil
        isEnabled = value?.action != nil
        if value?.inline == true { lineBreakMode = .byTruncatingMiddle }
        let text = value?.title ?? ""
        if title != text { caption(text) }
    }
}
