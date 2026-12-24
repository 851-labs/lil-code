import AppKit
import LilCodeClient
import LilCodeFixtures
import LilCodeUI

private enum WelcomeSample: String, CaseIterable {
    case ready = "Get Started"
    case thread = "First thread"
    case history = "Shared history"
}

extension ComponentStory {
    static let welcome = ComponentStory(
        "welcome", "Welcome", "chevron.left.forwardslash.chevron.right",
        "Open a new chat and start typing. You can try the harness picker with sample accounts.",
        variants: WelcomeSample.allCases.map(\.rawValue),
        keywords: ["onboarding", "first run", "subscription", "Codex", "ChatGPT", "Claude", "sign in"]
    ) { index in
        let sample = WelcomeSample.allCases[index]
        let root = ExampleGroup(.windowBackgroundColor)
        // The history example needs the app's minimum width to keep the sidebar
        // visible even when both of Pixelbook's own panels are open.
        let minimum = sample == .history ? 760 : WelcomeView.size.width
        let example = ComponentExample(
            root, widths: minimum...ComponentExample.columnWidth, resettable: true
        ) { _, _ in 540 }
        if sample != .ready {
            if sample == .history {
                example.note =
                    "Switch between Codex and Claude Code in the sidebar. Each conversation keeps its own draft."
            }
            firstThread(in: root, example: example, focus: false, history: sample == .history)
            return example
        }

        example.fixedSize = WelcomeView.size
        let welcome = WelcomeView()
        welcome.addSubview(ExampleWindowLights(toolbar: false))
        root.addSubview(welcome)
        root.arrange = { size in welcome.frame = CGRect(origin: .zero, size: size) }
        welcome.onGetStarted = { [weak root, weak example] in
            guard let root, let example else { return }
            firstThread(in: root, example: example, focus: true)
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
        in root: ExampleGroup, example: ComponentExample, focus: Bool, history: Bool = false
    ) {
        let workspace = ExampleWorkspace(firstRun: !history, sampleHistory: history)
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
