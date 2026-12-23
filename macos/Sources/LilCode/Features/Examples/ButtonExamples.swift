import AppKit
import LilCodeUI

extension ComponentStory {
    package static let buttons = ComponentStory(
        "buttons", "Buttons", "button.horizontal",
        "Try a primary action, undo a deletion, or compare text and symbol buttons. Each example keeps its own state.",
        variants: ButtonSection.supported.map(\.rawValue),
        keywords: ["icons", "accent", "red", "blue", "delete", "ghost", "hover"]
    ) { ButtonSection.supported[$0].make() }
}

package enum ButtonSection: String, CaseIterable {
    case primary = "Primary"
    case destructive = "Destructive"
    case ghost = "Ghost"
    case glass = "Liquid Glass"
    case actions = "Actions"
    case icons = "Icon buttons"
    case disabled = "Disabled buttons"

    package static var supported: [Self] {
        if #available(macOS 26, *) { return allCases }
        return allCases.filter { $0 != .glass }
    }

    @MainActor func make() -> ComponentExample {
        switch self {
        case .primary, .destructive: return confirmation()
        case .ghost: return ghostButtons()
        case .glass:
            if #available(macOS 26, *) { return glassButtons() }
            preconditionFailure("Liquid Glass requires macOS 26.")
        case .actions, .icons, .disabled: return actionButtons()
        }
    }

    @MainActor private func ghostButtons() -> ComponentExample {
        let root = ExampleGroup()
        let result = ComponentExample(root, widths: 202...760, resettable: true) { _, _ in 36 }
        result.note = "Hover over each button to reveal its background. Click to add, pin or clear a note."
        let add = ActionButton.circular("plus", tip: "Add note", style: .ghost)
        let pin = ActionButton("pin", "Pin", style: .ghost, size: .large)
        let clear = ActionButton("", "Clear", style: .ghost, size: .large)
        root.add(add, pin, clear)
        root.arrange = { size in
            let x = floor((size.width - 202) / 2)
            add.place(x, 1, 34, 34)
            pin.place(x + 38, 1, 90, 34)
            clear.place(x + 132, 1, 70, 34)
        }
        add.invoke = { [weak result] in result?.didChange("Note added") }
        pin.invoke = { [weak pin, weak result] in
            let pinned = pin?.icon == "pin"
            pin?.icon = pinned ? "pin.fill" : "pin"
            pin?.caption(pinned ? "Unpin" : "Pin")
            result?.didChange(pinned ? "Note pinned" : "Note unpinned")
        }
        clear.invoke = { [weak pin, weak result] in
            pin?.icon = "pin"
            pin?.caption("Pin")
            result?.didChange("Note cleared")
        }
        return result
    }

    @MainActor private func confirmation() -> ComponentExample {
        let root = ExampleGroup()
        let sample = ComponentExample(root, widths: 204...760, resettable: true) { _, _ in 36 }
        let destructive = self == .destructive
        sample.note =
            destructive
            ? "Delete a sample draft, then restore it. The red button affects only this example."
            : "Save uses the system accent color. Choose Cancel to reset the sample draft."
        let cancel = ActionButton("", "Cancel", size: .large)
        let role: ActionButton.Role = destructive ? .destructive : .primary
        let action = ActionButton("", destructive ? "Delete" : "Save", role: role, size: .large)
        root.add(cancel, action)
        root.arrange = { size in
            let x = floor((size.width - 204) / 2)
            cancel.place(x, 1, 88, 34)
            action.place(x + 98, 1, 106, 34)
        }
        let restore = { [weak action] in
            action?.caption(destructive ? "Delete" : "Save")
            action?.icon = ""
            action?.role = role
        }
        cancel.invoke = { [weak sample] in
            restore()
            sample?.didChange("Cancelled")
        }
        action.invoke = { [weak action, weak sample] in
            guard let action else { return }
            if destructive {
                if action.role == .destructive {
                    action.caption("Restore")
                    action.role = .standard
                    sample?.didChange("Draft deleted")
                } else {
                    restore()
                    sample?.didChange("Draft restored")
                }
            } else {
                action.icon = "checkmark"
                action.caption("Saved")
                sample?.didChange("Draft saved")
            }
        }
        return sample
    }

    @available(macOS 26, *)
    @MainActor private func glassButtons() -> ComponentExample {
        let root = ExampleGroup()
        let result = ComponentExample(root, widths: 156...760, resettable: true) { _, _ in 36 }
        result.note = "Try a capsule and a circular button with AppKit’s glass bezel."
        let follow = ActionButton("", "Follow")
        let pin = ActionButton.circular("pin", tip: "Pin")
        follow.controlSize = .large
        follow.bezelStyle = .glass
        follow.borderShape = .capsule
        pin.bezelStyle = .glass
        pin.borderShape = .circle
        root.add(follow, pin)
        root.arrange = { size in
            let x = floor((size.width - 156) / 2)
            follow.place(x, 1, 112, 34)
            pin.place(x + 122, 1, 34, 34)
        }
        follow.invoke = { [weak follow, weak result] in
            let active = follow?.title == "Follow"
            follow?.caption(active ? "Following" : "Follow")
            result?.didChange(active ? "Following" : "Unfollowed")
        }
        pin.invoke = { [weak pin, weak result] in
            let pinned = pin?.icon == "pin"
            pin?.icon = pinned ? "pin.fill" : "pin"
            pin?.toolTip = pinned ? "Unpin" : "Pin"
            pin?.setAccessibilityLabel(pin?.toolTip)
            result?.didChange(pinned ? "Pinned" : "Unpinned")
        }
        return result
    }

    @MainActor private func actionButtons() -> ComponentExample {
        let icons = self == .icons
        let run =
            icons
            ? ActionButton.circular("play.fill", tip: "Run sample") : ActionButton("", "Run", tip: "Run sample")
        let pin =
            icons
            ? ActionButton.circular("pin", tip: "Pin example") : ActionButton("pin", "Pin", tip: "Pin example")
        let more = ActionButton.circular("ellipsis", tip: "More options")
        let items = [run, pin, more]
        let root = ExampleGroup()
        let result = ComponentExample(root, widths: 212...760, resettable: self != .disabled) { _, _ in 36 }
        if self == .disabled {
            result.note = "The buttons keep their labels and spacing while their actions are unavailable."
        } else if icons {
            result.note = "These circular buttons use the same style as the reset and copy actions below."
        } else {
            result.note = "Click Run to switch to Stop, or open the More menu to choose another action."
        }
        for button in items {
            button.controlSize = .large
            root.addSubview(button)
            button.isEnabled = self != .disabled
        }
        root.arrange = { size in
            let widths: [CGFloat] = icons ? [34, 34, 34] : [75, 83, 34]
            var x = (size.width - widths.reduce(0, +) - 20) / 2
            for (item, width) in zip(items, widths) {
                item.place(x, 1, width, 34)
                x += width + 10
            }
        }
        var running = false
        run.invoke = { [weak run, weak result] in
            running.toggle()
            let action = running ? "Stop" : "Run"
            if icons { run?.icon = running ? "stop.fill" : "play.fill" }
            run?.caption(icons ? "" : action, accessibility: action)
            run?.toolTip = action + " sample"
            result?.didChange(running ? "Running" : "Stopped")
        }
        pin.invoke = { [weak pin, weak result] in
            guard let pin else { return }
            let pinned = pin.icon == "pin"
            pin.icon = pinned ? "pin.fill" : "pin"
            pin.toolTip = pinned ? "Unpin example" : "Pin example"
            pin.caption(icons ? "" : (pinned ? "Unpin" : "Pin"), accessibility: pin.toolTip)
            result?.didChange(pinned ? "Pinned" : "Unpinned")
        }
        more.invoke = { [weak more, weak result] in
            more?.choose(["Duplicate", "Rename", "Archive"], current: "") { value in result?.didChange(value) }
        }
        return result
    }
}
