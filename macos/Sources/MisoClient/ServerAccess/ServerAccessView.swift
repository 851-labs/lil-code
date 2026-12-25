import AppKit
import MisoMacUI

extension ServerReport {
    fileprivate var headline: String {
        switch connection {
        case .denied: return "Access denied"
        case .offline: return "Offline"
        case .ready: break
        }
        guard compatible else { return "Incompatible server" }
        if !canRead { return "Access unconfirmed" }
        if approval != nil && canDecide { return "Approval needed" }
        if !canSend(attachments: false) { return "Read only" }
        if updateAvailable { return availableUpdate != nil ? "Update available" : "Update waiting" }
        if !canSteer || !canSend(attachments: true) { return "Limited features" }
        return "Connected"
    }

    fileprivate var detail: String {
        switch connection {
        case .denied: return "Check access before retrying. Your drafts are still on this Mac."
        case .offline: return "Remote actions are paused. Nothing will be sent when the peer reconnects."
        case .ready: break
        }
        if api < 1 { return "This server needs API v1. Saved history may be outdated." }
        if api > 1 {
            return "This client uses API v1. Update the client to use API v\(api). Saved history may be outdated."
        }
        guard compatible else {
            return "This server lacks a required conversation method. Saved history may be outdated."
        }
        guard canRead else { return "This server hasn’t confirmed access to conversations." }
        if case .unknown = work {
            return "An unfamiliar activity state keeps new actions paused. You can still read conversations."
        }
        if access == nil {
            return "Reading was verified separately. This server can’t confirm permission to send or approve."
        }
        if approval != nil {
            guard canDecide else { return "The current account can’t respond to this approval." }
            return updateAvailable
                ? "The update will wait for your decision." : "Review this request before work continues."
        }
        if !canSend(attachments: false) {
            return "You can read conversations. Sending requires confirmed access and a supported turn request."
        }
        if updateAvailable {
            guard idle else { return "The current turn can finish before the server is updated." }
            guard availableUpdate != nil else { return "Only the owner can update this server." }
            return "The sample server is idle. Try the update to simulate a restart."
        }
        if !canSteer && !canSend(attachments: true) {
            return "You can send text. Update this server for attachments and steering."
        }
        if !canSteer { return "You can send turns. Steering is unavailable on this server." }
        if !canSend(attachments: true) { return "You can send text and steer turns. Attachments are unavailable." }
        return "You can read conversations, send attachments and steer running turns."
    }
}

/// A single native group shared by Accounts and the interactive guide.
package final class ServerAccessView: Surface {
    private let heading = label("Server access", 13, .labelColor, .semibold)
    private let sample = label("Sample data", 12, .secondaryLabelColor)
    private let panel = NSBox()
    private let symbol = NSImageView()
    let title = label("", 13, .labelColor, .semibold)
    private let host = label("", 12, .secondaryLabelColor)
    let detail = NSTextField(wrappingLabelWithString: "")
    private let rule = NSBox()
    private let proposal = label("", 13, .labelColor, .medium)
    let check = ActionButton("", "Check again")
    let deny = ActionButton("", "Deny", role: .destructive)
    let allow = ActionButton("", "Allow once", role: .primary)
    var send: (AccessState.Action) -> Void = { _ in }
    private var requestID: UUID?
    private var primaryAction: AccessState.Request = .check

    package init() {
        super.init()
        sample.alignment = .right
        panel.titlePosition = .noTitle
        panel.contentViewMargins = .zero
        panel.contentView = Surface()
        detail.font = .systemFont(ofSize: 13)
        detail.textColor = .secondaryLabelColor
        symbol.symbolConfiguration = .init(pointSize: 22, weight: .regular)
        symbol.setAccessibilityElement(false)
        rule.boxType = .separator
        for button in [check, deny, allow] {
            button.target = self
            button.action = #selector(press(_:))
        }
        add(heading, sample, panel)
        for view in [title, host, symbol, check, detail, rule, proposal, deny, allow] { panel.addSubview(view) }
    }
    required init?(coder: NSCoder) { nil }

    func render(_ state: AccessState) {
        let report = state.report
        requestID = report.approval?.id
        let ready = report.canRead && report.canSend(attachments: false)
        let name = ready ? (report.approval == nil ? "server.rack" : "hand.raised") : "exclamationmark.circle"
        symbol.image = NSImage(systemSymbolName: name, accessibilityDescription: nil)
        symbol.contentTintColor = ready ? .secondaryLabelColor : .systemOrange
        title.stringValue = state.receipt.map { "\(report.headline) · \($0)" } ?? report.headline
        host.stringValue =
            report.connection == .ready ? "\(report.host.rawValue) · API v\(report.api)" : report.host.rawValue
        detail.stringValue = report.detail
        primaryAction = report.availableUpdate.map(AccessState.Request.update) ?? .check
        switch state.pending {
        case .update: check.caption("Updating…")
        case .check: check.caption("Checking…")
        default: check.caption(report.availableUpdate == nil ? "Check again" : "Try update")
        }
        check.isEnabled = state.pending == nil
        for view in [proposal, deny, allow, rule] { view.isHidden = requestID == nil }
        proposal.stringValue = report.approval?.action ?? ""
        proposal.toolTip = report.approval?.folder
        deny.isEnabled = report.canDecide && state.pending == nil
        allow.isEnabled = deny.isEnabled
        if case .decide(_, let allowed) = state.pending {
            proposal.stringValue = allowed ? "Allowing once…" : "Denying…"
        }
        needsLayout = true
    }

    @objc private func press(_ button: ActionButton) {
        guard button.isEnabled else { return }
        if button === check {
            send(.request(primaryAction))
        } else if let requestID {
            send(.request(.decide(requestID, allow: button === allow)))
        }
    }

    package override func layout() {
        super.layout()
        let w = bounds.width
        heading.place(8, 0, w - 120, 20)
        sample.place(w - 108, 0, 100, 20)
        panel.place(0, 29, w, requestID == nil ? 113 : 166)
        symbol.place(12, 16, 28, 28)
        title.place(50, 11, w - 184, 19)
        host.place(50, 30, w - 184, 19)
        check.place(w - 126, 15, 114, 30)
        detail.place(15, 60, w - 30, 48)
        if requestID != nil {
            rule.place(14, 110, w - 28, 1)
            proposal.place(15, 127, w - 220, 20)
            deny.place(w - 197, 122, 78, 30)
            allow.place(w - 116, 122, 104, 30)
        }
    }
}

extension AccessSession {
    package func bind(_ view: ServerAccessView) {
        view.send = { [weak self] action in self?.send(action) }
        render = { [weak view] state in view?.render(state) }
        view.render(state)
    }
}
