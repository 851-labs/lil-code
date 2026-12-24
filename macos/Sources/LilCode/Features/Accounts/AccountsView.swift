import AppKit
import LilCodeUI

package final class AccountsView: Surface {
    private let model: ConversationModel
    let server = ServerAccessView()
    private let access = AccessSession(AccessSample.current.report)
    private let heading = label("Connections by host", 13, .labelColor, .semibold)
    private let host = NSSegmentedControl(
        labels: Host.allCases.map(\.rawValue), trackingMode: .selectOne,
        target: nil, action: nil)
    private let panel = NSBox()
    private let rows: [AccountRow]
    private var selected: Host = .mac

    package init(model: ConversationModel) {
        self.model = model
        rows = model.accounts.map { AccountRow(account: $0, model: model) }
        super.init(.windowBackgroundColor)
        host.target = self
        host.action = #selector(changeHost)
        host.controlSize = .large
        host.setAccessibilityLabel("Host")
        panel.titlePosition = .noTitle
        panel.contentViewMargins = .zero
        panel.contentView = Surface()
        add(heading, host, panel, server)
        access.bind(server)
        for row in rows { panel.addSubview(row) }
    }
    required init?(coder: NSCoder) { nil }

    package func refresh(opening: Bool) {
        if opening { selected = model.draft.identity.host }
        if access.state.report.host != selected {
            access.send(.replace(selected == .mac ? AccessSample.current.report : AccessSample.older.report))
        }
        host.selectedSegment = Host.allCases.firstIndex(of: selected) ?? 0
        for (row, account) in zip(rows, model.accounts) {
            row.refresh(account, selected)
        }
    }
    @objc private func changeHost() {
        guard Host.allCases.indices.contains(host.selectedSegment) else { return }
        selected = Host.allCases[host.selectedSegment]
        refresh(opening: false)
    }
    package override func layout() {
        super.layout()
        let width = bounds.width - 40
        let size = host.fittingSize
        heading.place(28, 24, width - size.width - 24, 21)
        host.place(bounds.width - size.width - 28, 32 - size.height / 2, size.width, size.height)
        let bottom = 62 + CGFloat(rows.count) * 64
        panel.place(20, 62, width, bottom - 62)
        server.place(20, bottom + 16, width, 143)
        for (i, row) in rows.enumerated() {
            row.place(0, CGFloat(i) * 64, width, 64)
        }
    }
}

private final class AccountRow: Surface {
    private let symbol = NSImageView()
    private let name = label("", 13, .labelColor, .semibold)
    private let provider = label("", 12, .secondaryLabelColor)
    private let status = NSTextField(labelWithString: "")
    private let indicator = NSImageView()
    private let change = ActionButton()
    private let divider = NSBox()
    private let model: ConversationModel
    private let accountID: String
    private var selectedHost: Host = .mac

    init(account: Account, model: ConversationModel) {
        self.model = model
        self.accountID = account.id
        super.init()
        name.stringValue = account.name
        provider.stringValue = account.provider
        symbol.image = NSImage(systemSymbolName: "person.crop.circle.fill", accessibilityDescription: nil)
        symbol.symbolConfiguration = .init(pointSize: 28, weight: .regular)
        symbol.contentTintColor = .secondaryLabelColor
        symbol.setAccessibilityElement(false)
        indicator.setAccessibilityElement(false)
        status.textColor = .secondaryLabelColor
        change.target = self
        change.action = #selector(changeConnection)
        divider.boxType = .separator
        divider.isHidden = account.id == model.accounts.last?.id
        add(symbol, name, provider, indicator, status, change, divider)
    }
    required init?(coder: NSCoder) { nil }
    func refresh(_ account: Account, _ host: Host) {
        selectedHost = host
        let connected = account.connected.contains(host)
        indicator.image = NSImage(
            systemSymbolName: connected ? "checkmark.circle.fill" : "minus.circle", accessibilityDescription: nil)
        indicator.contentTintColor = connected ? .systemGreen : .secondaryLabelColor
        status.stringValue = connected ? "Connected" : "Disconnected"
        change.caption(connected ? "Disconnect" : "Connect")
        change.role = connected ? .destructive : .primary
        let help = "\(change.title) \(account.name) on \(host.rawValue)"
        change.setAccessibilityLabel(help)
        change.toolTip = help
        needsLayout = true
    }
    @objc private func changeConnection() {
        guard let account = model.accounts.first(where: { $0.id == accountID }) else { return }
        model.perform(.connection(accountID, selectedHost, !account.connected.contains(selectedHost)))
    }
    override func layout() {
        super.layout()
        let w = bounds.width
        let size = change.fittingSize
        let buttonWidth = max(100, size.width)
        let statusX = w - buttonWidth - 144
        symbol.place(10, 14, 36, 36)
        name.place(54, 13, statusX - 60, 20)
        provider.place(54, 33, statusX - 60, 19)
        indicator.place(statusX, 22, 18, 18)
        status.place(statusX + 22, 22, 106, 20)
        change.place(w - buttonWidth - 10, 32 - size.height / 2, buttonWidth, size.height)
        divider.place(10, 63, w - 20, 1)
    }
}
