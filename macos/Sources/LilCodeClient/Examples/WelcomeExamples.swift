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
        ) { _, _ in 540 }
        if sample == .thread {
            firstThread(.codex, in: root, example: example, focus: false)
            return example
        }

        example.fixedSize = WelcomeView.size
        let welcome = WelcomeView()
        welcome.addSubview(ExampleWindowLights(toolbar: false))
        root.addSubview(welcome)
        root.arrange = { size in welcome.frame = CGRect(origin: .zero, size: size) }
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
        content.addSubview(ExampleWindowLights(), positioned: .below, relativeTo: content.palette)
        root.subviews = [content]
        root.arrange = { size in content.frame = CGRect(origin: .zero, size: size) }
        root.needsLayout = true
        example.fixedSize = nil
        guard focus else { return }
        root.window?.layoutIfNeeded()
        content.window?.makeFirstResponder(content.composer.editor)
        // The new editor can sit just below the fold on a short page.
        if let preview = root.enclosingScrollView {
            let editor = content.composer.convert(content.composer.bounds, to: preview)
            preview.scrollToVisible(editor.insetBy(dx: 0, dy: -16))
        }
        WelcomeTransition.reveal(content)
    }
}
