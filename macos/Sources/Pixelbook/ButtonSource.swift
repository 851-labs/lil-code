import LilCodeClient

extension ControlSource {
    static func buttons(_ section: ButtonSection) -> String {
        switch section {
        case .primary:
            return """
                let cancel = Tool("", "Cancel", size: .large)
                let save = Tool("", "Save", role: .primary, size: .large)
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
                let cancel = Tool("", "Cancel", size: .large)
                let delete = Tool("", "Delete", role: .destructive, size: .large)
                let restore = { [weak delete] in
                    delete?.caption("Delete")
                    delete?.role = .destructive
                }
                cancel.invoke = restore
                delete.invoke = { [weak delete] in
                    guard let delete else { return }
                    if delete.role == .destructive {
                        delete.caption("Restore")
                        delete.role = .standard
                    } else {
                        restore()
                    }
                }
                """
        case .ghost:
            return """
                let add = Tool.circular("plus", tip: "Add note", style: .ghost)
                let pin = Tool("pin", "Pin", style: .ghost, size: .large)
                let clear = Tool("", "Clear", style: .ghost, size: .large)
                add.invoke = { print("Note added") }
                pin.invoke = { [weak pin] in
                    let pinned = pin?.icon == "pin"
                    pin?.icon = pinned ? "pin.fill" : "pin"
                    pin?.caption(pinned ? "Unpin" : "Pin")
                }
                clear.invoke = { [weak pin] in
                    pin?.icon = "pin"
                    pin?.caption("Pin")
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
