import AppKit
import MisoMacUI

extension Sidebar {
    func promptForSection(renaming id: UUID? = nil, moving thread: UUID? = nil) {
        let previous = model.sections.first { $0.id == id }
        guard id == nil || previous != nil else { return }
        let row = id.map { SidebarRow.Item.group(.custom($0)) } ?? thread.map(SidebarRow.Item.thread)
        editName(
            at: row, title: id == nil ? "New Section" : "Rename Section", field: "Section name",
            current: previous?.name,
            validate: { [weak self] raw in
                guard let self, id == nil || model.sections.contains(where: { $0.id == id }),
                    thread == nil || model.threads.contains(where: { $0.id == thread && !$0.archived })
                else { return nil }
                return ThreadSection.validName(raw, among: model.sections, excluding: id)
            },
            accept: { [weak self] name in
                if let id {
                    self?.organize(.rename(id, name))
                } else {
                    self?.organize(.create(ThreadSection(id: UUID(), name: name), moving: thread), reveal: thread)
                }
            })
    }

    func promptForThread(_ id: UUID) {
        guard let thread = model.threads.first(where: { $0.id == id }) else { return }
        editName(
            at: .thread(id), title: "Rename Thread", field: "Thread name", current: thread.title,
            validate: { [weak self] raw in
                guard self?.model.threads.contains(where: { $0.id == id }) == true else { return nil }
                return ThreadSection.cleaned(raw, limit: 200)
            }, accept: { [weak self] name in self?.organize(.title(id, name), reveal: id) })
    }

    private func editName(
        at item: SidebarRow.Item?, title: String, field: String, current: String?,
        validate: @escaping (String) -> String?, accept: @escaping (String) -> Void
    ) {
        guard canOrganize, let window, window.attachedSheet == nil else { return }
        editor?.dismiss()
        let anchor: NSView = item.flatMap { list.row(for: $0) } ?? newThread
        let host = nameHost ?? SidebarNameEditor.makeHost()
        nameHost = host
        guard let sheet = host.content as? SidebarNameEditor else { return }
        sheet.configure(
            title: title, fieldLabel: field, current: current, validate: validate, accept: accept)
        guard host.present(relativeTo: anchor) else { return }
        sheet.field.selectText(nil)
    }
}

/// A small native editor in the same window. The field editor retains IME
/// composition and Popper restores focus on cancel or completion.
final class SidebarNameEditor: Surface, NSTextFieldDelegate {
    let field = NSTextField()
    let submit = ActionButton("", "Create", role: .primary)
    private let heading = label("", 13, .labelColor, .semibold)
    private let cancel = ActionButton("", "Cancel", style: .ghost)
    private let hint = label("", NSFont.smallSystemFontSize, .secondaryLabelColor)
    private var current: String?
    private var validate: (String) -> String? = { _ in nil }
    private var accept: (String) -> Void = { _ in }
    private weak var host: Popper?

    fileprivate static func makeHost() -> Popper {
        let sheet = SidebarNameEditor()
        let host = Popper(content: sheet) { CGSize(width: min(284, $0.width), height: 126) }
        sheet.host = host
        return host
    }

    private init() {
        super.init()
        let panel = NSVisualEffectView()
        panel.material = .popover
        panel.blendingMode = .withinWindow
        panel.wantsLayer = true
        panel.layer?.cornerRadius = 14
        panel.layer?.masksToBounds = true
        panel.autoresizingMask = [.width, .height]
        layer?.shadowColor = NSColor.black.cgColor
        layer?.shadowRadius = 12
        layer?.shadowOpacity = 0.2
        layer?.shadowOffset = .init(width: 0, height: -4)
        setAccessibilityRole(.group)
        field.delegate = self
        field.maximumNumberOfLines = 1
        field.lineBreakMode = .byTruncatingTail
        field.controlSize = .large
        cancel.invoke = { [weak self] in self?.dismiss() }
        submit.invoke = { [weak self] in self?.commit() }
        add(panel, heading, field, hint, cancel, submit)
    }

    required init?(coder: NSCoder) { nil }

    fileprivate func configure(
        title: String, fieldLabel: String, current: String?, validate: @escaping (String) -> String?,
        accept: @escaping (String) -> Void
    ) {
        self.current = current
        self.validate = validate
        self.accept = accept
        heading.stringValue = title
        setAccessibilityLabel(title)
        field.placeholderString = fieldLabel
        field.setAccessibilityLabel(fieldLabel)
        field.stringValue = current ?? ""
        submit.caption(current == nil ? "Create" : "Rename")
        check()
        needsLayout = true
    }

    override func layout() {
        super.layout()
        let inner = bounds.width - 28
        heading.place(14, 10, inner, 18)
        field.place(14, 33, inner, 27)
        hint.place(14, 63, inner, 16)
        let width = max(72, submit.fitted)
        submit.place(bounds.width - width - 14, 84, width, 28)
        cancel.place(submit.frame.minX - 75, 84, 68, 28)
    }

    func dismiss() { host?.dismiss() }
    func controlTextDidChange(_ obj: Notification) { check() }

    func control(_ control: NSControl, textView: NSTextView, doCommandBy command: Selector) -> Bool {
        guard !textView.hasMarkedText() else { return false }
        switch command {
        case #selector(NSResponder.insertNewline(_:)): commit()
        case #selector(NSResponder.cancelOperation(_:)): dismiss()
        default: return false
        }
        return true
    }

    private func check() {
        let name = validate(field.stringValue)
        submit.isEnabled = name != nil && name != current
        let invalid = name == nil && !field.stringValue.isEmpty
        hint.stringValue =
            invalid
            ? (ThreadSection.cleaned(field.stringValue, limit: 120) == nil
                ? "Choose a shorter, single-line name." : "Choose a unique section name.") : ""
        field.setAccessibilityHelp(hint.stringValue)
    }

    private func commit() {
        guard host?.isPresented == true, let name = validate(field.stringValue), name != current else {
            check()
            return
        }
        dismiss()
        accept(name)
    }
}
