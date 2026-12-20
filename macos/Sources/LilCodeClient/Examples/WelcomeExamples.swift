import AppKit
import LilCodeUI

private enum WelcomeSample: String, CaseIterable {
    case ready = "Ready to connect"
    case thread = "First thread"
    case setup = "Set up a provider"
    case busy = "Connecting"
    case retry = "Sign in again"
}

extension ComponentStory {
    package static let welcome = ComponentStory(
        "welcome", "Welcome", "chevron.left.forwardslash.chevron.right",
        "Choose a sample subscription and start typing. Accounts, projects and messages stay in Pixelbook.",
        variants: WelcomeSample.allCases.map(\.rawValue),
        keywords: ["onboarding", "first run", "subscription", "Codex", "ChatGPT", "Claude", "sign in"]
    ) { index in
        let sample = WelcomeSample.allCases[index]
        let root = ExampleGroup(.windowBackgroundColor)
        let example = ComponentExample(
            root, widths: WelcomeView.size.width...ComponentExample.columnWidth, resettable: sample != .busy
        ) { _, _ in max(540, WelcomeView.size.height) }
        if sample == .thread {
            firstThread(.codex, in: root, example: example, focus: false)
            return example
        }

        let welcome = WelcomeView()
        root.addSubview(welcome)
        root.arrange = { size in
            let width = WelcomeView.size.width
            let height = WelcomeView.size.height
            welcome.place((size.width - width) / 2, (size.height - height) / 2, width, height)
        }
        var available = sample == .setup ? [] : Set(WelcomeView.Provider.allCases)
        welcome.render(
            available: available, busy: sample == .busy ? "Connecting to Codex…" : nil,
            error: sample == .retry ? "Run codex login in Terminal, sign in with ChatGPT, then retry." : nil)
        welcome.onChoose = { [weak root, weak example] provider in
            guard let root, let example else { return }
            firstThread(provider, in: root, example: example, focus: true)
        }
        welcome.onSetup = { [weak welcome, weak example] provider in
            available.insert(provider)
            welcome?.render(available: available)
            example?.didChange("Sample provider ready")
        }
        welcome.onMoreOptions = { [weak example] in
            example?.didChange("Provider setup and separately billed API keys are available in Lil Code")
        }
        example.onFirstDisplay = { [weak welcome] in
            // The initial page mounts just before the gallery window opens.
            // Leave offscreen review snapshots on the completed illustration.
            Task { @MainActor [weak welcome] in
                guard let welcome, welcome.window?.isVisible == true else { return }
                welcome.animateIn()
            }
        }
        return example
    }

    private static func firstThread(
        _ provider: WelcomeView.Provider, in root: ExampleGroup, example: ComponentExample, focus: Bool
    ) {
        let account = provider == .codex ? ExampleWorkspace.codex : ExampleWorkspace.claude
        let workspace = ExampleWorkspace(account: account, firstRun: true)
        workspace.attach(to: example)
        let content = Content(model: workspace.model)
        root.subviews = [content]
        root.arrange = { size in content.frame = CGRect(origin: .zero, size: size) }
        root.needsLayout = true
        guard focus else { return }
        root.layoutSubtreeIfNeeded()
        content.window?.makeFirstResponder(content.composer.editor)
        WelcomeTransition.reveal(content)
    }
}
