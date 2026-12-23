import AppKit
import QuartzCore

@testable import LilCodeClient
@testable import LilCodeLive
@testable import LilCodeUI
@testable import Pixelbook

/// The same native views as a connected draft. Keep the responses entirely
/// in memory, including the list of folders. No server, login or filesystem
/// grant is involved. The only system dialog is cancelled in an empty folder.
@MainActor
final class InteractionProjects {
    private let connection: WindowConnection
    private let root: Content
    let host: NSWindow
    let meter: InteractionMeter
    private var context: ContextBar { root.context }
    private var project: ComboBox { context.project }
    private var cancelled: Bool?
    private var request: Task<Void, Never>?
    private let empty = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)

    init() throws {
        connection = WindowConnection(Self.state(nil))
        root = Content(model: ConversationModel(connection: connection))
        host = makeWindow(content: root, size: CGSize(width: 1180, height: 800))
        meter = try InteractionMeter(host, scroll: root.transcript.scroll)
        try FileManager.default.createDirectory(at: empty, withIntermediateDirectories: false)
        connection.send = { [weak self] intent in self?.handle(intent) }
        history.browser.changed = { [weak self] in
            guard let self, let state = history.browser.presentation(in: InteractionHistory.catalog) else {
                return
            }
            root.model.apply(state)
        }
    }

    func close() {
        request?.cancel()
        (host.attachedSheet as? NSOpenPanel)?.cancel(nil)
        meter.stop()
        host.close()
        try? FileManager.default.removeItem(at: empty)
    }

    private static let folders = InteractionHistory.folders
    private let history = InteractionHistory()

    private static func state(_ id: String?) -> ConnectedState {
        let folder = folders.first { $0.id == id }
        var state = ConnectedState(
            project: folder?.name ?? "No project", provider: "Codex", accountID: "demo",
            accountName: "Demo", projectID: id, projectPath: folder?.path)
        state.canSend = true
        InteractionHistory.catalog.apply(to: &state)
        if let id {
            state.projectBinding = "binding-" + id
            state.canRequestApproval = true
            state.branches = ["HEAD", "main", "experiment"]
        }
        return state
    }

    private func handle(_ intent: WindowIntent) {
        switch intent {
        case .select(let id):
            if let id {
                history.show(id)
            } else {
                history.browser.cancel()
                root.model.apply(Self.state(nil))
            }
        case .chooseProject(let id):
            root.model.apply(Self.state(id))
        case .edit(nil, let input):
            var updated = connection.state
            updated.fresh = input
            root.model.apply(updated)
        case .addProject:
            // The live draft locks its controls before an asynchronous
            // chooser request. Time both that feedback and the native sheet.
            var waiting = connection.state
            waiting.locked = true
            waiting.choosingProject = true
            root.model.apply(waiting)
            cancelled = nil
            request = Task { [weak self] in
                guard let self, !Task.isCancelled else { return }
                let folder = await ProjectPicker.choose(in: host, directory: empty)
                guard !Task.isCancelled else { return }
                cancelled = folder == nil
                root.model.apply(Self.state(nil))
            }
        default:
            break
        }
    }

    private func open(_ box: ComboBox, named name: String) async throws {
        guard box.isEnabled, !box.isHiddenOrHasHiddenAncestor else {
            throw ReadingError.message("Disabled picker " + name)
        }
        try await meter.measure(
            name + ".open", { box.sendAction(box.action, to: box.target) },
            changed: {
                box.panel.window === self.host && box.isAccessibilityExpanded()
                    && !box.panel.isHiddenOrHasHiddenAncestor && !box.panel.visibleRect.isEmpty
            })
    }

    private func choose(_ box: ComboBox, _ name: String, _ id: String) async throws {
        guard box.options.contains(where: { $0.id == id }), box.selectedID != id else {
            throw ReadingError.message("Unexpected initial value in " + name)
        }
        try await meter.measure(
            name + ".choose", { box.panel.onSelect(id) },
            changed: { box.selectedID == id })
    }

    func round(_ i: Int) async throws {
        let target = Self.folders[15 + i % 8]
        try await open(project, named: "folders")
        try await meter.measure(
            "folders.search", { project.panel.query = target.name },
            changed: { project.panel.query == target.name })
        guard let editor = host.fieldEditor(true, for: project.panel.field) as? NSTextView else {
            throw ReadingError.message("Project search editor unavailable")
        }
        try await meter.measure(
            "folders.choose",
            {
                let panel = project.panel
                guard
                    panel.control(
                        panel.field, textView: editor, doCommandBy: #selector(NSResponder.insertNewline(_:)))
                else { throw ReadingError.message("Project search ignored Return") }
            }, changed: { project.selectedID == "folder:" + target.id && !project.isAccessibilityExpanded() })
        guard root.composer.access.isEnabled, !context.location.isHidden,
            !context.location.isEnabled, root.model.draft.access == .none
        else { throw ReadingError.message("Fresh folder unexpectedly granted access") }
        try await open(root.composer.access, named: "permission")
        try await choose(root.composer.access, "permission", Access.ask.rawValue)
        try await open(context.location, named: "checkout")
        try await choose(context.location, "checkout", Location.worktree.rawValue)
        try await open(context.branch, named: "branch")
        try await choose(context.branch, "branch", "experiment")
        try await open(project, named: "noProject")
        try await choose(project, "noProject", "none")
        guard context.location.isHidden, context.branch.isHidden,
            root.composer.access.isHidden, root.model.draft.access == .none
        else { throw ReadingError.message("Project controls or permissions leaked to a standalone draft") }
        try await open(context.host, named: "localHost")
        try await meter.measure(
            "localHost.escape",
            {
                let panel = context.host.panel
                guard
                    panel.control(
                        panel.field, textView: editor, doCommandBy: #selector(NSResponder.cancelOperation(_:)))
                else { throw ReadingError.message("Host picker ignored Escape") }
            }, changed: { !context.host.isAccessibilityExpanded() })
        try await management()
        try await dialog()
        try await history.round(root, meter: meter)
    }

    private var manager: ComboPanel? {
        project.accessibilityLinkedUIElements()?.compactMap { $0 as? ComboPanel }.first {
            $0.accessibilityLabel() == "Manage Projects"
        }
    }

    private func management() async throws {
        try await open(project, named: "projectMenu")
        try await meter.measure(
            "manage.open", { project.panel.onSelect("manage") },
            changed: { manager?.window === host && manager?.visibleRect.isEmpty == false })
        guard let manager else { throw ReadingError.message("Missing Manage Projects panel") }
        let id = "folder:p0"
        for hidden in [true, false] {
            try await meter.measure(
                hidden ? "manage.hide" : "manage.show", { manager.onSelect(id) },
                changed: {
                    self.project.options.contains { $0.id == id } != hidden
                        && self.project.selectedID == "none" && self.root.model.draft.access == .none
                })
        }
        try await meter.measure(
            "manage.dismiss", { manager.onDismiss() },
            changed: { self.manager == nil })
    }

    private func dialog() async throws {
        try await open(project, named: "addProject")
        var start = 0.0
        try await meter.measure(
            "addProject.request",
            {
                start = CACurrentMediaTime()
                project.panel.onSelect("add")
            }, changed: { !project.isEnabled && connection.state.choosingProject })
        // Finder can wait on file providers during NSOpenPanel initialization.
        // Keep that time in the measured result, including multi-second stalls.
        try await meter.settle(timeout: 75) {
            self.host.attachedSheet?.isVisible == true || self.cancelled != nil
        }
        guard let panel = host.attachedSheet as? NSOpenPanel, panel.isVisible else {
            throw ReadingError.message("No project folder chooser")
        }
        meter.observe("addProject.window", since: start)
        let cancel = CACurrentMediaTime()
        panel.cancel(nil)
        try await meter.settle { self.cancelled != nil && self.host.attachedSheet == nil && !panel.isVisible }
        meter.observe("addProject.cancel", since: cancel)
        guard cancelled == true, connection.state.projectID == nil else {
            throw ReadingError.message("Folder chooser did not cancel cleanly")
        }
        request = nil
    }
}
