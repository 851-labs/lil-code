extension ControlSource {
    static func form(sectioned: Bool) -> String {
        if !sectioned {
            return """
                let form = GroupedForm([
                    .init("Navigation", rows: [
                        .init("Back", value: "⌘["),
                        .init("Forward", value: "⌘]"),
                        .init("Command Palette", value: "⌘K"),
                    ]),
                ])
                """
        }
        return """
            let motion = NSSwitch()
            let timestamps = NSSwitch()
            for toggle in [motion, timestamps] { toggle.controlSize = .small }
            motion.state = .on
            let form = GroupedForm([
                .init("Appearance", rows: [
                    .init("Animate sidebar and inspector", trailing: motion),
                    .init("Show thread timestamps", trailing: timestamps),
                ], footer: "Animations also follow the Reduce Motion setting in macOS."),
                .init("New thread", rows: [
                    .init("Project", value: "Notes"),
                    .init("Host", value: "This Mac"),
                ]),
            ])
            """
    }

    static let navigation = """
        let list = NavigationList<String>("Folders")
        var expanded = true
        var selected = "Notes"
        let render = { [weak list] in
            var folder = NavigationItem("projects", "Projects", symbol: "folder", role: .group)
            folder.expanded = expanded
            var rows = [folder]
            if expanded {
                for name in ["Notes", "Calendar"] {
                    var child = NavigationItem(name, name, symbol: "doc")
                    child.parent = folder.id
                    child.indentation = 18
                    rows.append(child)
                }
            }
            rows.append(.init("Archive", "Archive", symbol: "archivebox"))
            list?.apply(rows, selected: selected)
        }
        list.onSelect = { id, _ in
            selected = id
            render()
        }
        list.onDisclosure = { _ in
            expanded.toggle()
            render()
        }
        render()
        """

    static func popper(above: Bool) -> String {
        """
        let trigger = ActionButton("tag", "Choose label")
        let panel = ComboPanel(placeholder: "Search labels…")
        let position = Popper.Placement(side: .\(above ? "above" : "below"), alignment: .center, gap: 6)
        let popper = Popper(content: panel, placement: position) { _ in panel.intrinsicContentSize }
        let items = ["Design", "Documentation", "Testing"].map {
            ComboOption($0, $0, symbol: "tag")
        }
        panel.update(items, selected: nil)
        trigger.invoke = { [weak trigger] in
            guard let trigger else { return }
            if popper.isPresented {
                popper.dismiss()
            } else if popper.present(relativeTo: trigger) {
                panel.focusSearch()
            }
        }
        panel.onDismiss = { [weak popper] in popper?.dismiss() }
        panel.onSelect = { [weak trigger, weak panel, weak popper] id in
            panel?.update(items, selected: id)
            trigger?.title = id
            popper?.dismiss()
        }
        popper.onDismiss = { [weak panel] in panel?.query = "" }
        """
    }
}
