import AppKit
import LilCodeUI

extension Content {
    func toggleCommands() {
        if palette.isHidden {
            layoutSubtreeIfNeeded()
            palette.present(paletteActions())
        } else {
            palette.dismiss()
        }
    }

    func paletteActions() -> [PaletteAction] {
        var items: [PaletteAction] = [
            PaletteAction("New thread", icon: "square.and.pencil", hint: "⌘N", keywords: "create conversation") {
                [weak self] in
                guard let self else { return }
                model.perform(.new(model.project))
                window?.makeFirstResponder(composer.editor)
            },
            PaletteAction("Settings…", icon: "gearshape", hint: "⌘.", keywords: "preferences general shortcuts") {
                [weak self] in
                self?.openSettings(.general)
            },
            PaletteAction("Manage accounts", icon: "person.crop.circle", keywords: "host connections provider") {
                [weak self] in
                self?.openSettings(.accounts)
            },
            PaletteAction(
                motion.target.x == 0 ? "Show sidebar" : "Hide sidebar", icon: "sidebar.left", hint: "⌃⌘S"
            ) {
                [weak self] in
                self?.toggleSidebar()
            },
        ]
        items.insert(
            PaletteAction(
                reviewing ? "Hide inspector" : "Show inspector", icon: "sidebar.right", hint: "⇧⌘D",
                keywords: "review changes diff files patch"
            ) { [weak self] in
                self?.toggleChanges()
            }, at: 1)
        if let thread = model.current {
            let id = thread.id
            items.append(
                PaletteAction("Jump to latest message", icon: "arrow.down.to.line") { [weak self] in
                    self?.transcript.toLatest()
                })
            if case .waiting = thread.phase {
                items.insert(
                    PaletteAction("Review approval", icon: "checkmark.shield", hint: "⇧⌘R") { [weak self] in
                        self?.transcript.focusReview()
                    }, at: 1)
            }
            if case .failed = thread.phase, model.available {
                items.insert(
                    PaletteAction("Retry failed turn", icon: "arrow.clockwise") { [weak model] in
                        model?.perform(.retry(id))
                    }, at: 1)
            }
            if !thread.phase.canSend {
                items.insert(
                    PaletteAction("Stop current turn", icon: "stop.circle", hint: "⌃⌘.") { [weak model] in
                        if model?.selected == id { model?.perform(.stop) }
                    }, at: 1)
            }
        } else {
            let place: Location = model.draft.location == .local ? .worktree : .local
            items.append(
                PaletteAction(
                    "Use \(place.rawValue)", icon: "arrow.triangle.branch", keywords: "location checkout"
                ) { [weak model] in
                    model?.perform(.location(place))
                })
        }
        for access in Access.allCases where model.draft.access != access {
            items.append(
                PaletteAction(access.rawValue, icon: "checkmark.shield", hint: "Access") { [weak model] in
                    model?.perform(.access(access))
                })
        }
        for project in model.projects {
            items.append(
                PaletteAction("New thread in \(project)", icon: "folder", hint: "Project") { [weak self] in
                    self?.model.perform(.new(project))
                })
        }
        return items
    }
}
