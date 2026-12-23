import AppKit
import LilCodeClient

/// The same item can have a live preview and disclosure children. Filtering
/// rebuilds only the navigation items and keeps the mounted example intact.
@MainActor final class CatalogItem {
    let title: String
    let story: ComponentStory?
    let children: [CatalogItem]
    var id: String { story?.id ?? title }
    var leaves: [ComponentStory] { (story.map { [$0] } ?? []) + children.flatMap(\.leaves) }

    init(_ story: ComponentStory, children: [CatalogItem] = []) {
        self.title = story.title
        self.story = story
        self.children = children
    }

    init(_ section: String, _ items: [CatalogItem]) {
        self.title = section
        self.story = nil
        self.children = items
    }

    func filtered(by terms: [Substring], prefix: String = "") -> CatalogItem? {
        if terms.isEmpty { return self }
        // An exact child ID ("code") takes priority over a partial match
        // in a parent's keywords ("Codex").
        let targetsChild = children.contains { item in terms.contains { $0.lowercased() == item.id } }
        let termsForStory = targetsChild ? [] : (story?.variants ?? []) + (story?.keywords ?? [])
        let text = ([prefix, title, id] + termsForStory).joined(separator: " ")
        if terms.allSatisfy({ text.localizedCaseInsensitiveContains(String($0)) }) { return self }
        let matches = children.compactMap { $0.filtered(by: terms, prefix: text) }
        if matches.isEmpty { return nil }
        if let story { return CatalogItem(story, children: matches) }
        return CatalogItem(title, matches)
    }
}

@MainActor enum Catalog {
    // Register shared stories from LilCode/Features/Examples and Pixelbook-only guides here.
    // The catalog drives search, --list and the offscreen review command.
    static let sections: [CatalogItem] = [
        CatalogItem(
            "Conversation",
            [
                CatalogItem(
                    .transcript,
                    children: (ComponentStory.transcriptBlocks + [
                        .approval, .failure, .working, .playback, .benchmarks,
                    ]).map {
                        CatalogItem($0)
                    }),
                CatalogItem(.welcome), CatalogItem(.composer), CatalogItem(.location),
            ]),
        CatalogItem("Performance", [CatalogItem(.stress)]),
        CatalogItem(
            "Navigation",
            [
                CatalogItem(.panels),
                CatalogItem(.sidebar, children: [CatalogItem(.sections)]), CatalogItem(.changes),
                CatalogItem(.settings), CatalogItem(.accounts, children: [CatalogItem(.serverAccess)]),
            ]),
        CatalogItem(
            "Primitives",
            [
                CatalogItem(.toolbar), CatalogItem(.buttons), CatalogItem(.segmented),
                CatalogItem(.tooltips), CatalogItem(.combo), CatalogItem(.popper), CatalogItem(.menu),
                CatalogItem(.palette), CatalogItem(.groupedForm), CatalogItem(.navigationList),
                CatalogItem(.splitter),
            ]),
        CatalogItem(
            "Foundations",
            [
                CatalogItem(.symbols), CatalogItem(.colors), CatalogItem(.typography), CatalogItem(.markdown),
                CatalogItem(.surfaces),
            ]),
    ]
    static let all = sections.flatMap(\.leaves)

    static func componentID(_ id: String) -> String {
        switch id {
        case "harness-symbols": "symbols"
        case "combo-box": "combobox"
        case "codex-transcript": "transcript"
        default: id
        }
    }

    static func matching(_ text: String) -> [CatalogItem] {
        let terms = text.split(whereSeparator: \.isWhitespace)
        return sections.compactMap { $0.filtered(by: terms) }
    }

    static func path(_ id: String, nodes: [CatalogItem] = sections) -> [CatalogItem] {
        for item in nodes {
            if item.id == id { return [item] }
            let nested = path(id, nodes: item.children)
            if !nested.isEmpty { return [item] + nested }
        }
        return []
    }
}

extension ComponentStory {
    var previewStyle: ExampleFrame.Style {
        switch id {
        case Self.panels.id, Self.settings.id, Self.welcome.id, Self.splitter.id, Self.surfaces.id: .window
        case Self.benchmarks.id, Self.stress.id, Self.symbols.id, Self.colors.id, Self.typography.id: .page
        default: .card
        }
    }

    func matchingSection(for query: String) -> Int {
        let path = Catalog.path(id).map(\.title)
        let common = (path + [id] + keywords).joined(separator: " ")
        let terms = query.split(whereSeparator: \.isWhitespace)
            .filter { !common.localizedCaseInsensitiveContains(String($0)) }
        guard !terms.isEmpty else { return 0 }
        return variants.firstIndex { name in
            terms.allSatisfy { name.localizedCaseInsensitiveContains(String($0)) }
        } ?? 0
    }

    // Stress-test variants change the stream count in a single scene.
    var hasContents: Bool { variants.count > 1 && id != Self.stress.id }
}
