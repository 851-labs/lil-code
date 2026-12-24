import AppKit
import LilCodeClient
import LilCodeFixtures
import LilCodeUI

private enum ComposerSample: String, CaseIterable {
    case empty = "No project"
    case draft = "Draft"
    case multiline = "Multiline"
    case disconnected = "Disconnected"
    case read = "Read only"
    case ask = "Ask before edits and commands"
    case api = "API billing"
    case picker = "Choose Harness"

    @MainActor var workspace: ExampleWorkspace? {
        let folder = ExampleWorkspace.fieldbook
        switch self {
        case .empty: return ExampleWorkspace()
        case .draft:
            return ExampleWorkspace(project: folder, input: .init(text: "Test the new sidebar shortcuts."))
        case .multiline:
            let text = """
                Review the latest draft.

                • Preserve the cursor position
                • Keep the active project visible
                • Check undo after switching tabs
                """
            return ExampleWorkspace(project: folder, input: .init(text: text))
        case .disconnected: return nil
        case .read:
            return ExampleWorkspace(
                account: ExampleWorkspace.claude, project: folder,
                input: .init(text: "How does the map choose colors?", access: .readOnly))
        case .ask:
            return ExampleWorkspace(project: folder, input: .init(text: "Run the tests.", access: .ask))
        case .api: return ExampleWorkspace(account: ExampleWorkspace.api)
        case .picker: return ExampleWorkspace(firstRun: true)
        }
    }
}

extension ComponentStory {
    static let approval = ComponentStory(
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

    static let failure = ComponentStory(
        "failure", "Failure", "exclamationmark.triangle", "Retry a failed turn or check the disconnected state.",
        variants: ["Retry", "Disconnected"]
    ) { variant in
        turn(.failed("The connection closed before the reply finished."), connected: variant == 0)
    }

    static let working = ComponentStory(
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
            footer.isHidden ? status.arrange(width: width) : footer.height(for: width)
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

    static let composer = ComponentStory(
        "composer", "Composer", "square.and.pencil",
        "Switch sample accounts or change access for a project. Return sends a sample turn. Shift-Return adds a line.",
        variants: ComposerSample.allCases.map(\.rawValue) + ["Send and Stop"],
        keywords: ["permissions", "access", "account", "subscription", "harness", "picker"]
    ) { index in
        guard index < ComposerSample.allCases.count else { return primaryActions() }
        let sample = ComposerSample.allCases[index]
        if let workspace = sample.workspace {
            let example = composerExample(model: workspace.model, workspace: workspace).sample
            if sample == .ask {
                example.note = "Send to preview a request to run swift test in the sample folder."
            } else if sample == .picker {
                example.note = "Type before choosing a harness. These sample accounts never contact a provider."
            }
            return example
        }
        let model = ConversationModel(client: MockClient())
        model.perform(.host(.mini))
        model.draft.text = "Review my changes."
        return composerExample(model: model).sample
    }

    /// Exercise the production controls without starting a conversation.
    private static func primaryActions() -> ComponentExample {
        let group = ExampleGroup()
        let sample = ComponentExample(group, widths: 280...480) { _, _ in 59 }
        let states: [(String, ComposerPrimary)] = [
            ("Empty", .send(enabled: false)), ("Ready", .send(enabled: true)),
            ("Sending", .stop(enabled: true)), ("Stopping", .stop(enabled: false)),
            ("Approval", .waitingForApproval),
        ]
        let controls = states.map { title, state in
            let caption = label(title, 11, .secondaryLabelColor)
            caption.alignment = .center
            let button = ActionButton.circular("arrow.up", tip: "Send")
            button.renderPrimary(
                state, send: { [weak sample] in sample?.didChange("Send") },
                stop: { [weak sample] in sample?.didChange("Stop") })
            group.add(button, caption)
            return (button, caption)
        }
        group.arrange = { size in
            let width = size.width / CGFloat(controls.count)
            for (index, pair) in controls.enumerated() {
                let x = width * CGFloat(index)
                pair.0.place(x + (width - 30) / 2, 2, 30, 30)
                pair.1.place(x, 38, width, 17)
            }
        }
        sample.note = "Try Send and Stop. The other three buttons show when those actions are unavailable."
        return sample
    }

    /// Keep the stress scene's local client independent of window snapshots.
    static func composerExample()
        -> (sample: ComponentExample, editor: NSTextView, draft: () -> String)
    {
        composerExample(model: ConversationModel(client: MockClient()))
    }

    private static func composerExample(model: ConversationModel, workspace: ExampleWorkspace? = nil)
        -> (sample: ComponentExample, editor: NSTextView, draft: () -> String)
    {
        let group = ExampleGroup()
        let composer = Composer(model: model)
        let footer = TurnFooter()
        let context = workspace.map { ContextBar(model: $0.model) }
        let settings = workspace == nil ? SettingsPresenter(model: model, preferences: DisplayPreferences()) : nil
        composer.openAccounts = { [weak composer] in settings?.open(.accounts, from: composer?.window) }
        group.add(composer, footer)
        if let context { group.addSubview(context) }
        let example = ComponentExample(group, widths: 440...760, resettable: true) { width, _ in
            composer.height + (footer.isHidden ? 0 : footer.height(for: width) + 16)
                + (context?.isHidden == false ? 36 : 0)
        }
        group.arrange = { size in
            footer.place(0, 0, size.width, footer.height(for: size.width))
            context?.place(0, 0, size.width, 29)
            composer.place(0, size.height - composer.height, size.width, composer.height)
        }
        composer.heightChanged = { [weak example] in example?.needsMeasurement() }
        let refresh = { [weak example, weak composer, weak settings, weak model, weak footer, weak context] in
            guard let model, let footer else { return }
            settings?.content.refresh()
            composer?.refresh()
            context?.refresh()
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
        if let workspace {
            workspace.attach(to: example)
        } else {
            example.stop = { [weak model, weak settings] in
                settings?.close()
                model?.changed = {}
                model?.perform(.stop)
            }
        }
        return (example, composer.editor, { [weak model] in model?.draft.text ?? "" })
    }

    static let location = ComponentStory(
        "context", "Project Bar", "arrow.triangle.branch",
        "Choose a host and project on New Thread. With project access, choose a folder or a worktree and base branch.",
        variants: ["No Project", "Local", "Worktree", "Simulated host"],
        keywords: ["new thread", "add project", "manage projects", "folders", "base branch"]
    ) { variant in
        let workspace: ExampleWorkspace? =
            switch variant {
            case 0: ExampleWorkspace()
            case 1, 2:
                ExampleWorkspace(
                    project: ExampleWorkspace.fieldbook, input: .init(worktree: variant == 2, access: .ask))
            default: nil
            }
        let model = workspace?.model ?? ConversationModel(client: MockClient())
        let bar = ContextBar(model: model)
        let example = ComponentExample(bar, widths: 380...760, resettable: true) { _, _ in 30 }
        workspace?.attach(to: example)
        model.changed = { [weak bar, weak example, weak model] in
            bar?.refresh()
            guard let model else { return }
            example?.didChange("\(model.project) · \(model.draft.location.rawValue) · \(model.draft.branch)")
        }
        bar.refresh()
        return example
    }

    static let accounts = ComponentStory(
        "accounts", "Accounts", "person.crop.circle",
        "Switch saved accounts in the composer or try a simulated host connection. No credentials are used.",
        variants: ["Saved accounts", "This Mac", "Mac mini", "Account setup"]
    ) { variant in
        if variant == 3 { return AccountSetupExample().make() }
        if variant == 0 {
            let workspace = ExampleWorkspace()
            let example = composerExample(model: workspace.model, workspace: workspace).sample
            example.note = "Choose the account next to Send. API keys are billed separately."
            return example
        }
        let model = ConversationModel(client: MockClient())
        if variant == 2 { model.perform(.host(.mini)) }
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
