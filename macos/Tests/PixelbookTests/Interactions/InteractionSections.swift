import AppKit

@testable import LilCodeClient
@testable import Pixelbook

extension InteractionTour {
    /// Keep the menu (and its weak action target) alive through dispatch.
    private func useMenu(
        _ measurement: String, _ title: String, on row: SidebarRow.Item? = nil,
        in submenu: String? = nil,
        changed: () -> Bool
    ) async throws {
        let menu = sidebar.contextMenu(for: row)
        defer { withExtendedLifetime(menu) {} }
        let level = submenu.flatMap { menu.item(withTitle: $0)?.submenu } ?? menu
        guard let item = level.item(withTitle: title) else {
            throw ReadingError.message("Missing action " + title)
        }
        try await meter.measure(measurement, { try invoke(item) }, changed: changed)
    }

    private func edit(
        _ name: String, action: String, row: SidebarRow.Item?, value: String?, changed: () -> Bool
    ) async throws {
        try await useMenu(
            name + ".open", action, on: row,
            changed: {
                guard let field = sidebar.editor?.field else { return false }
                return field.window === host && !field.visibleRect.isEmpty && field.currentEditor() != nil
            })
        guard let sheet = sidebar.editor, let editor = sheet.field.currentEditor() as? NSTextView else {
            throw ReadingError.message("Name editor lost focus")
        }
        if let value {
            try await meter.measure(
                name + ".type",
                {
                    editor.insertText(value, replacementRange: editor.selectedRange())
                },
                changed: { sheet.field.stringValue == value && sheet.submit.isEnabled })
        }
        try await meter.measure(
            name + (value == nil ? ".cancel" : ".save"),
            {
                let command =
                    value == nil
                    ? #selector(NSResponder.cancelOperation(_:)) : #selector(NSResponder.insertNewline(_:))
                editor.doCommand(by: command)
            }, changed: { sidebar.editor == nil && changed() })
    }

    func editSections(_ i: Int) async throws {
        let current = model.selected
        let draft = model.draft
        let project = model.project
        let before = model.sections.map(\.id)
        let name = "Inbox \(i)"
        try await edit(
            "section.create", action: "New Section…", row: nil, value: name,
            changed: { model.sections.last?.name == name && sidebar.rows.contains { $0.title == name } })
        guard let section = model.sections.last else {
            throw ReadingError.message("New section missing")
        }
        let heading = SidebarRow.Item.group(.custom(section.id))
        let next = "Staging \(i)"
        try await edit(
            "section.rename", action: "Rename Section…", row: heading, value: next,
            changed: { sidebar.rows.contains { $0.item == heading && $0.title == next } })
        try await useMenu(
            "section.moveUp", "Move Up", on: heading,
            changed: { model.sections.dropLast().last?.id == section.id })
        try await useMenu(
            "section.moveDown", "Move Down", on: heading,
            changed: { model.sections.last?.id == section.id })
        try await useMenu(
            "section.delete", "Delete Section", on: heading,
            changed: {
                model.sections.map(\.id) == before && !sidebar.rows.contains { $0.item == heading }
            })
        try await edit(
            "section.dismiss", action: "New Section…", row: nil, value: nil,
            changed: { model.sections.map(\.id) == before })
        let item = SidebarRow.Item.thread(fixture.movable)
        let title = "Review \(i)"
        try await edit(
            "thread.rename", action: "Rename…", row: item, value: title,
            changed: { sidebar.rows.contains { $0.item == item && $0.title == title } })
        let shown = sidebar.arrangement.properties.contains(.host)
        for toggle in [!shown, shown] {
            try await useMenu(
                toggle ? "properties.showHost" : "properties.hideHost", "Host", in: "Properties",
                changed: { sidebar.arrangement.properties.contains(.host) == toggle })
        }
        guard current == model.selected, model.project == project, draft.text == model.draft.text,
            draft.access == model.draft.access, draft.identity == model.draft.identity
        else { throw ReadingError.message("Editing the sidebar affected the current conversation") }
    }

    func disclose(_ mode: SidebarGrouping) async throws {
        guard
            let row = sidebar.rows.first(where: { row in
                switch (mode, row.item) {
                case (.project, .group(.project)), (.host, .group(.host)): return true
                default: return false
                }
            }), case .group(let group) = row.item
        else {
            throw ReadingError.message("Missing \(mode.rawValue) group")
        }
        let thread = model.selected
        let count = sidebar.rows.count
        for closed in [true, false] {
            try await meter.measure(
                "group." + mode.rawValue + (closed ? ".collapse" : ".expand"),
                { sidebar.list.disclose(row.item) },
                changed: {
                    sidebar.arrangement.collapsed.contains(group) == closed
                        && (closed ? sidebar.rows.count < count : sidebar.rows.count == count)
                })
            guard model.selected == thread else {
                throw ReadingError.message("Header selected a project")
            }
        }
    }
}
