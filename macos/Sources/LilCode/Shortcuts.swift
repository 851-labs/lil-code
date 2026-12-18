import AppKit

/// All application key equivalents, including intentional aliases, live here.
/// Local editor and list commands still travel through the responder chain.
package enum Shortcut: CaseIterable {
    case back, forward, previousItem, nextItem, selectItem
    case newThread, newInProject, send, newline, review, stop
    case palette, sidebar, inspector, settings
    case general, accounts, shortcuts, nextSection, previousSection
    case find, previousExample, nextExample, resetExample, fit, grid
    case close, minimize, hide, quit, undo, redo, cut, copy, paste, selectAll

    enum Group: String, CaseIterable {
        case navigation = "Navigation"
        case threads = "Threads"
        case window = "Window"
        case settings = "In Settings"
        case playground = "In Playground"
        case common = "Application"
        case editing = "Editing"
    }

    struct Key: Equatable {
        let key: String
        let modifiers: NSEvent.ModifierFlags

        init(_ key: String, _ modifiers: NSEvent.ModifierFlags = .command) {
            self.key = key
            self.modifiers = modifiers
        }

        // NSMenu matches the shifted character for punctuation. Registering
        // both commands as "]" would make Forward swallow Next Sidebar Item.
        var menuEquivalent: String {
            guard modifiers.contains(.shift) else { return key }
            switch key {
            case "[": return "{"
            case "]": return "}"
            default: return key
            }
        }

        var display: String {
            let symbols: [(NSEvent.ModifierFlags, String)] = [
                (.control, "⌃"), (.option, "⌥"), (.shift, "⇧"), (.command, "⌘"),
            ]
            let prefix = symbols.compactMap { modifiers.contains($0.0) ? $0.1 : nil }.joined()
            let name = ["\r": "↩", "\t": "Tab", "\u{f700}": "↑", "\u{f701}": "↓"][key] ?? key.uppercased()
            return prefix + name
        }

        func matches(_ event: NSEvent) -> Bool {
            guard event.modifierFlags.intersection([.command, .option, .control, .shift]) == modifiers else {
                return false
            }
            if key == "\t" { return event.keyCode == 48 }
            return event.charactersIgnoringModifiers?.lowercased() == menuEquivalent
        }
    }

    struct Definition {
        let group: Group
        let title: String
        let keys: [Key]
        let numbered: Bool

        init(
            _ group: Group, _ title: String, _ key: String, _ modifiers: NSEvent.ModifierFlags = .command,
            alias: Key? = nil
        ) {
            self.group = group
            self.title = title
            keys = [Key(key, modifiers)] + [alias].compactMap { $0 }
            numbered = false
        }

        init(_ group: Group, _ title: String, numbers: NSEvent.ModifierFlags) {
            self.group = group
            self.title = title
            keys = (1...9).map { Key(String($0), numbers) }
            numbered = true
        }
    }

    var definition: Definition {
        switch self {
        case .back: .init(.navigation, "Back", "[")
        case .forward: .init(.navigation, "Forward", "]")
        case .previousItem:
            .init(
                .navigation, "Previous Sidebar Item", "[", [.command, .shift],
                alias: Key("\u{f700}", [.command, .option]))
        case .nextItem:
            .init(
                .navigation, "Next Sidebar Item", "]", [.command, .shift],
                alias: Key("\u{f701}", [.command, .option]))
        case .selectItem: .init(.navigation, "Select Visible Thread", numbers: .command)
        case .newThread: .init(.threads, "New Thread", "n")
        case .newInProject: .init(.threads, "New Thread in Project", numbers: [.command, .option])
        case .send: .init(.threads, "Send", "\r", .command, alias: Key("\r", []))
        case .newline: .init(.threads, "Insert a New Line", "\r", .shift)
        case .review: .init(.threads, "Review Request", "r", [.command, .shift])
        case .stop: .init(.threads, "Stop", ".", [.command, .control])
        case .palette: .init(.window, "Command Palette…", "k")
        case .sidebar: .init(.window, "Toggle Sidebar", "s", [.command, .control])
        case .inspector: .init(.window, "Toggle Inspector", "d", [.command, .shift])
        case .settings: .init(.window, "Settings…", ".", alias: Key(","))
        case .general: .init(.settings, "General", "1")
        case .accounts: .init(.settings, "Accounts", "2")
        case .shortcuts: .init(.settings, "Shortcuts", "3")
        case .nextSection: .init(.settings, "Next Section", "\t", .control)
        case .previousSection: .init(.settings, "Previous Section", "\t", [.control, .shift])
        case .find: .init(.playground, "Find Component…", "f")
        case .previousExample: .init(.playground, "Previous Component", "[")
        case .nextExample: .init(.playground, "Next Component", "]")
        case .resetExample: .init(.playground, "Reset Example", "r")
        case .fit: .init(.playground, "Fit Preview", "0")
        case .grid: .init(.playground, "Toggle Grid", "g")
        case .close: .init(.common, "Close Window", "w")
        case .minimize: .init(.common, "Minimize", "m")
        case .hide: .init(.common, "Hide Application", "h")
        case .quit: .init(.common, "Quit Application", "q")
        case .undo: .init(.editing, "Undo", "z")
        case .redo: .init(.editing, "Redo", "z", [.command, .shift])
        case .cut: .init(.editing, "Cut", "x")
        case .copy: .init(.editing, "Copy", "c")
        case .paste: .init(.editing, "Paste", "v")
        case .selectAll: .init(.editing, "Select All", "a")
        }
    }

    package var hint: String { definition.keys[0].display }
    package func help(_ title: String) -> String { title + "  " + hint }

    var description: String {
        let definition = definition
        if definition.numbered, let last = definition.keys.last { return hint + "–" + last.display }
        return definition.keys.map(\.display).joined(separator: "   or   ")
    }

    var settingsRow: (String, String) { (definition.title, description) }

    static var groups: [(String, [(String, String)])] {
        Group.allCases.map { group in
            (group.rawValue, allCases.filter { $0.definition.group == group }.map(\.settingsRow))
        }
    }

    enum Context: CaseIterable { case main, settings, playground }

    static func commands(in context: Context) -> [Self] {
        allCases.filter { command in
            switch command.definition.group {
            case .editing, .common: true
            case .navigation: context == .main || (context == .settings && [.back, .forward].contains(command))
            case .threads: context == .main
            case .window:
                context == .main || (context == .playground && [.sidebar, .palette].contains(command))
                    || (context == .settings && command == .settings)
            case .settings: context == .settings
            case .playground: context == .playground
            }
        }
    }
}

extension NSMenu {
    /// The responder chain owns plain Return. A numbered command has one menu item per destination.
    @discardableResult
    package func bind(
        _ command: Shortcut, _ selector: Selector, target: AnyObject? = nil, title: String? = nil,
        index: Int? = nil
    ) -> NSMenuItem {
        let definition = command.definition
        let keys = definition.keys
        let position = index ?? 0
        let key = keys.indices.contains(position) ? keys[position] : nil
        func add(_ shortcut: Shortcut.Key?) -> NSMenuItem {
            let item = addItem(
                withTitle: title ?? definition.title, action: selector,
                keyEquivalent: shortcut?.menuEquivalent ?? "")
            item.keyEquivalentModifierMask = shortcut?.modifiers ?? []
            item.target = target
            if let index { item.tag = index }
            return item
        }
        let item = add(key)
        if !definition.numbered {
            for key in keys.dropFirst() where !key.modifiers.isEmpty {
                let alias = add(key)
                alias.isHidden = true
                alias.allowsKeyEquivalentWhenHidden = true
            }
        }
        return item
    }

    package func bindEditing() {
        bind(.undo, Selector(("undo:")))
        bind(.redo, Selector(("redo:")))
        addItem(.separator())
        bind(.cut, #selector(NSText.cut(_:)))
        bind(.copy, #selector(NSText.copy(_:)))
        bind(.paste, #selector(NSText.paste(_:)))
        bind(.selectAll, #selector(NSText.selectAll(_:)))
    }
}
