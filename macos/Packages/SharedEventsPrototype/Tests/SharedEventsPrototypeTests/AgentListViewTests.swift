import AppKit
import LilCodeUI
import Testing

@testable import SharedEventsPrototype

/// The fixture swaps clients outside the view. It drives exactly the same
/// control for an immediate preview and for delayed, invalidated snapshots.
@MainActor private final class AgentListView {
    let list = NavigationList<Agent.ID>("Agents")
    var send: (AgentListState.Action) -> Void = { _ in }

    init() {
        list.animationsEnabled = false
        list.onSelect = { [weak self] id, _ in self?.send(.select(id)) }
    }

    func render(_ state: AgentListState) {
        let rows = state.agents.map { agent in
            var item = NavigationItem(agent.id, agent.name, symbol: "person")
            item.detail = agent.running ? "Running" : "Idle"
            return item
        }
        list.apply(rows, selected: state.selectedID, animated: false)
    }
}

@MainActor private final class PreviewClient: EventClient {
    var readStops = 0
    var streamStops = 0

    func subscribe(_ scope: StreamScope, receive: @escaping @MainActor (StreamSignal) -> Void) -> Cancel {
        receive(.ready)
        return { self.streamStops += 1 }
    }

    func read(_ scope: StreamScope, completion: @escaping @MainActor (Snapshot?) -> Void) -> Cancel {
        completion(Snapshot(revision: 1, agents: sampleAgents(100)))
        return { self.readStops += 1 }
    }
}

@MainActor struct AgentListViewTests {
    private func bind(_ hub: SharedEvents, to view: AgentListView) -> AgentWindow {
        let window = hub.open(sampleScope, render: view.render)
        view.send = { [weak window] in window?.send($0) }
        return window
    }

    @Test func sameViewForPreviewAndStreamKeepsNativeScrollAndFocus() throws {
        _ = NSApplication.shared
        let preview = PreviewClient()
        let previewHub = SharedEvents(client: preview, scheduleRetry: { _ in {} })
        let reference = AgentListView()
        let previewWindow = bind(previewHub, to: reference)
        defer { previewWindow.close() }
        #expect(preview.readStops == 1)

        let client = ControlledClient()
        let hub = client.makeHub()
        let view = AgentListView()
        let window = NSWindow(
            contentRect: CGRect(x: 0, y: 0, width: 320, height: 220),
            styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = view.list
        let binding = bind(hub, to: view)
        defer {
            binding.close()
            window.close()
        }
        #expect(view.list.items.isEmpty)
        let stream = try #require(client.streams.first)
        stream.deliver(.ready)
        client.reads[0].deliver(Snapshot(revision: 1, agents: sampleAgents(100)))
        #expect(view.list.items == reference.list.items)
        #expect(binding.state == previewWindow.state)

        view.list.layoutSubtreeIfNeeded()
        #expect(window.makeFirstResponder(view.list))
        view.list.reveal("80")
        let row = try #require(view.list.row(for: "80"))
        #expect(row.accessibilityPerformPress())
        #expect(binding.state.selectedID == "80")
        #expect(previewWindow.state.selectedID == nil)
        let scroll = view.list.documentVisibleRect.origin.y
        #expect(scroll > 0)

        stream.deliver(.changed)
        client.reads[1].deliver(Snapshot(revision: 2, agents: sampleAgents(100, running: true)))
        #expect(view.list.items.allSatisfy { $0.detail == "Running" })
        #expect(view.list.selectedID == "80")
        #expect(view.list.documentVisibleRect.origin.y == scroll)
        #expect(window.firstResponder === view.list)
        previewWindow.close()
        #expect(preview.streamStops == 1)
    }
}
