import LilCodeClient

extension ControlSource {
    static func buttons(_ section: ButtonSection) -> String {
        switch section {
        case .primary:
            return """
                let cancel = Tool("", "Cancel")
                let save = Tool("", "Save")
                for button in [cancel, save] { button.controlSize = .large }
                save.bezelColor = .controlAccentColor
                save.invoke = { [weak save] in
                    save?.icon = "checkmark"
                    save?.caption("Saved")
                }
                cancel.invoke = { [weak save] in
                    save?.icon = ""
                    save?.caption("Save")
                }
                """
        case .destructive:
            return """
                let cancel = Tool("", "Cancel")
                let delete = Tool("", "Delete")
                for button in [cancel, delete] { button.controlSize = .large }
                delete.hasDestructiveAction = true
                delete.bezelColor = .systemRed
                let restore = { [weak delete] in
                    delete?.caption("Delete")
                    delete?.hasDestructiveAction = true
                    delete?.bezelColor = .systemRed
                }
                cancel.invoke = restore
                delete.invoke = { [weak delete] in
                    guard let delete else { return }
                    if delete.hasDestructiveAction {
                        delete.caption("Restore")
                        delete.hasDestructiveAction = false
                        delete.bezelColor = nil
                    } else {
                        restore()
                    }
                }
                """
        case .glass:
            return """
                if #available(macOS 26, *) {
                    let follow = Tool("", "Follow")
                    follow.controlSize = .large
                    follow.bezelStyle = .glass
                    follow.borderShape = .capsule
                    let pin = Tool.circular("pin", tip: "Pin")
                    pin.bezelStyle = .glass
                    pin.borderShape = .circle
                    follow.invoke = { [weak follow] in
                        follow?.caption(follow?.title == "Follow" ? "Following" : "Follow")
                    }
                    pin.invoke = { [weak pin] in
                        let pinned = pin?.icon == "pin"
                        pin?.icon = pinned ? "pin.fill" : "pin"
                        pin?.toolTip = pinned ? "Unpin" : "Pin"
                        pin?.setAccessibilityLabel(pin?.toolTip)
                    }
                }
                """
        case .actions, .icons, .disabled: return actions(section)
        }
    }

    private static func actions(_ section: ButtonSection) -> String {
        let icons = section == .icons
        let run =
            icons ? #"Tool.circular("play.fill", tip: "Run sample")"# : #"Tool("", "Run", tip: "Run sample")"#
        let pin = icons ? #"Tool.circular("pin", tip: "Pin example")"# : #"Tool("pin", "Pin", tip: "Pin example")"#
        let pinTitle = icons ? "\"\"" : #"pinned ? "Unpin" : "Pin""#
        return """
            let run = \(run)
            let pin = \(pin)
            let more = Tool.circular("ellipsis", tip: "More options")
            for button in [run, pin, more] {
                button.controlSize = .large
                button.isEnabled = \(section != .disabled)
            }
            var running = false
            run.invoke = { [weak run] in
                running.toggle()
                \(icons ? #"run?.icon = running ? "stop.fill" : "play.fill""# : #"run?.caption(running ? "Stop" : "Run")"#)
                run?.toolTip = running ? "Stop sample" : "Run sample"
            }
            pin.invoke = { [weak pin] in
                let pinned = pin?.icon == "pin"
                pin?.icon = pinned ? "pin.fill" : "pin"
                pin?.toolTip = pinned ? "Unpin example" : "Pin example"
                pin?.caption(\(pinTitle), accessibility: pin?.toolTip)
            }
            more.invoke = { [weak more] in
                more?.choose(["Duplicate", "Rename", "Archive"], current: "") { print($0) }
            }
            """
    }
}
