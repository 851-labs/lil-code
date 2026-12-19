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
            PaletteAction(
                "New thread", icon: "square.and.pencil", hint: Shortcut.newThread.hint,
                keywords: "create conversation"
            ) {
                [weak self] in self?.startDraft()
            },
            PaletteAction(
                "Settings…", icon: "gearshape", hint: Shortcut.settings.hint,
                keywords: "preferences general shortcuts"
            ) {
                [weak self] in
                self?.openSettings(.general)
            },
            PaletteAction("Manage accounts", icon: "person.crop.circle", keywords: "host connections provider") {
                [weak self] in
                self?.openSettings(.accounts)
            },
            PaletteAction(
                motion.target.x == 0 ? "Show sidebar" : "Hide sidebar", icon: "sidebar.left",
                hint: Shortcut.sidebar.hint
            ) {
                [weak self] in
                self?.toggleSidebar()
            },
        ]
        items.insert(
            PaletteAction(
                reviewing ? "Hide inspector" : "Show inspector", icon: "sidebar.right",
                hint: Shortcut.inspector.hint,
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
                    PaletteAction("Review approval", icon: "checkmark.shield", hint: Shortcut.review.hint) {
                        [weak self] in
                        self?.transcript.focusReview()
                    }, at: 1)
            }
            if case .failed = thread.phase, model.available {
                items.insert(
                    PaletteAction("Retry failed turn", icon: "arrow.clockwise") { [weak model] in
                        model?.perform(.retry(id))
                    }, at: 1)
            }
            if !thread.phase.canSend && model.connection?.state.canStop != false {
                items.insert(
                    PaletteAction("Stop current turn", icon: "stop.circle", hint: Shortcut.stop.hint) {
                        [weak model] in
                        if model?.selected == id { model?.perform(.stop) }
                    }, at: 1)
            }
        } else if model.connection?.state.coding != false {
            let place: Location = model.draft.location == .local ? .worktree : .local
            items.append(
                PaletteAction(
                    "Use \(place.rawValue)", icon: "arrow.triangle.branch", keywords: "location checkout"
                ) { [weak model] in
                    model?.perform(.location(place))
                })
        }
        let allowsAccess =
            model.connection == nil || (model.selected == nil && model.connection?.state.canChooseAccess == true)
        for access in Access.allCases where allowsAccess && model.draft.access != access {
            let title = model.connection != nil && access == .ask ? "Read and edit" : access.rawValue
            items.append(
                PaletteAction(title, icon: "checkmark.shield", hint: "Access") { [weak model] in
                    model?.perform(.access(access))
                })
        }
        if history.canGoBack {
            items.append(
                PaletteAction(
                    "Back", icon: "chevron.backward", hint: Shortcut.back.hint, keywords: "history previous"
                ) { [weak self] in self?.navigate(-1) })
        }
        if history.canGoForward {
            items.append(
                PaletteAction(
                    "Forward", icon: "chevron.forward", hint: Shortcut.forward.hint, keywords: "history next"
                ) { [weak self] in self?.navigate(1) })
        }
        if !sidebar.visibleThreads.isEmpty {
            items.append(
                PaletteAction(
                    "Previous sidebar item", icon: "arrow.up", hint: Shortcut.previousItem.hint, keywords: "thread"
                ) { [weak self] in self?.sidebar.advance(-1) })
            items.append(
                PaletteAction(
                    "Next sidebar item", icon: "arrow.down", hint: Shortcut.nextItem.hint, keywords: "thread"
                ) { [weak self] in self?.sidebar.advance(1) })
        }
        let keys = Shortcut.newInProject.definition.keys
        for (index, project) in model.projects.enumerated() {
            let hint = keys.indices.contains(index) ? keys[index].display : "Project"
            items.append(
                PaletteAction("New thread in \(project)", icon: "folder", hint: hint, keywords: "project") {
                    [weak self] in
                    self?.startDraft(in: project)
                })
        }
        return items
    }
}
