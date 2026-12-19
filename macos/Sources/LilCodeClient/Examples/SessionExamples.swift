import AppKit
import LilCodeUI

extension ComponentStory {
    package static let approval = ComponentStory(
        "approval", "Approval", "checkmark.shield",
        "Allow or decline an edit. Reset to try the other action.",
        variants: ["Connected", "Disconnected", "Long path"]
    ) { variant in
        let request =
            variant == 2
            ? Approval(
                action: "Update test snapshots for the sidebar and inspector",
                folder: "~/Worktrees/lil-code/Tests/Workspace/Inspector/Review/Fixtures/Conversation/Examples")
            : MockClient.review
        return turn(.waiting(request), connected: variant != 1)
    }

    package static let failure = ComponentStory(
        "failure", "Failure", "exclamationmark.triangle", "Retry a failed turn or check the disconnected state.",
        variants: ["Retry", "Disconnected"]
    ) { variant in
        turn(.failed("The connection closed before the reply finished."), connected: variant == 0)
    }

    package static let working = ComponentStory(
        "working", "Working Indicator", "waveform",
        "The native progress indicator runs while a reply is streaming.",
        variants: ["This Mac", "Mac mini"]
    ) { turn(.streaming, agent: $0 == 0 ? "Codex · Work on This Mac" : "Claude · Personal on Mac mini") }

    private static func turn(
        _ phase: Phase, agent: String = "Codex · Work on This Mac",
        connected: Bool = true
    ) -> ComponentExample {
        let root = ExampleGroup()
        let footer = TurnFooter()
        let status = BlockRow()
        footer.show(phase, agent: agent, available: connected)
        root.add(footer, status)
        status.isHidden = true
        let resettable =
            switch phase {
            case .failed, .waiting: connected
            case .streaming, .idle: false
            }
        let example = ComponentExample(root, widths: 300...730, resettable: resettable) { width, _ in
            footer.isHidden ? status.arrange(width: width) : footer.height
        }
        root.arrange = { size in
            footer.frame = CGRect(origin: .zero, size: size)
            status.frame = footer.frame
        }
        let finish: (String) -> Void = { [weak footer, weak status, weak example] message in
            footer?.show(.idle, agent: agent)
            status?.show(.status(message), expanded: false)
            status?.isHidden = false
            example?.didChange(message)
            example?.needsMeasurement()
        }
        footer.onDecision = { _, allow in finish(allow ? "Approved once" : "Declined") }
        footer.onRetry = { finish("Retry completed") }
        return example
    }

    package static let composer = ComponentStory(
        "composer", "Composer", "square.and.pencil",
        "Type a message. Return sends a sample turn, Shift-Return adds a line.",
        variants: ["Empty", "Draft", "Multiline", "Disconnected"]
    ) { variant in
        composerExample(variant).sample
    }

    /// Tests and interactive previews share a real native composer. Its editor
    /// and model are isolated from every app window and other example.
    package static func composerExample(_ variant: Int = 0)
        -> (sample: ComponentExample, editor: NSTextView, draft: () -> String)
    {
        let model = ConversationModel(client: MockClient())
        if variant == 3 { model.perform(.host(.mini)) }
        model.draft.text =
            [
                "", "Test the new sidebar shortcuts.",
                "Review the latest draft.\n\n• Preserve the cursor position\n• Keep the active project visible\n• Check undo after switching tabs",
                "Review my changes.",
            ][variant]
        let group = ExampleGroup()
        let composer = Composer(model: model)
        let footer = TurnFooter()
        let settings = SettingsPresenter(model: model, preferences: WindowPreferences())
        composer.openAccounts = { [weak composer] in settings.open(.accounts, from: composer?.window) }
        group.add(composer, footer)
        let example = ComponentExample(group, widths: 440...760, resettable: true) { _, _ in
            return composer.height + (footer.isHidden ? 0 : footer.height + 16)
        }
        group.arrange = { size in
            footer.place(0, 0, size.width, footer.height)
            composer.place(0, size.height - composer.height, size.width, composer.height)
        }
        composer.heightChanged = { [weak example] in example?.needsMeasurement() }
        let refresh = { [weak example, weak composer, weak settings, weak model, weak footer] in
            guard let model, let footer else { return }
            settings?.content.refresh()
            composer?.refresh()
            let phase = model.current?.phase ?? .idle
            footer.show(
                phase, agent: model.draft.identity.provider,
                available: model.available)
            if let selected = model.selected {
                footer.onDecision = { [weak model] request, allow in
                    model?.perform(.respond(selected, request, allow))
                }
                footer.onRetry = { [weak model] in model?.perform(.retry(selected)) }
                switch phase {
                case .streaming: example?.didChange("Sending…")
                case .waiting: example?.didChange("Waiting for approval")
                case .failed: example?.didChange("Failed")
                case .idle: example?.didChange("Turn ended")
                }
            }
            example?.needsMeasurement()
        }
        model.changed = refresh
        refresh()
        example.stop = { [weak model, weak settings] in
            settings?.close()
            model?.changed = {}
            model?.perform(.stop)
        }
        return (example, composer.editor, { [weak model] in model?.draft.text ?? "" })
    }

    package static let location = ComponentStory(
        "context", "Project Bar", "arrow.triangle.branch",
        "Choose a project, branch, location and host for a new thread.",
        variants: ["Local", "Worktree"]
    ) { variant in
        let model = ConversationModel(client: MockClient())
        if variant == 1 { model.perform(.location(.worktree)) }
        let bar = ContextBar(model: model)
        let example = ComponentExample(bar, widths: 380...760, resettable: true) { _, _ in 30 }
        model.changed = { [weak bar, weak example, weak model] in
            bar?.refresh()
            guard let model else { return }
            example?.didChange("\(model.project) · \(model.draft.identity.host.rawValue)")
        }
        bar.refresh()
        return example
    }

    package static let accounts = ComponentStory(
        "accounts", "Accounts", "person.crop.circle",
        "Switch machines and try connecting an account. No credentials are used.",
        variants: ["This Mac", "Mac mini"]
    ) { variant in
        let model = ConversationModel(client: MockClient())
        if variant == 1 { model.perform(.host(.mini)) }
        let view = AccountsView(model: model)
        let example = ComponentExample(view, widths: 456...720, resettable: true) { _, _ in 421 }
        model.changed = { [weak view, weak example] in
            view?.refresh(opening: false)
            example?.didChange("Connection changed")
        }
        view.refresh(opening: true)
        return example
    }
}
