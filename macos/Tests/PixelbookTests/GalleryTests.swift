import AppKit
import Testing

@testable import LilCodeClient
@testable import LilCodeUI
@testable import Pixelbook

@MainActor
struct GalleryTests {
    private func fixture(width: CGFloat = 1220, height: CGFloat = 870) -> (NSWindow, Gallery) {
        _ = NSApplication.shared
        return galleryWindow(size: CGSize(width: width, height: height), story: .transcript)
    }

    @Test func colorRowsShowAndCopyTheActiveAppearanceIncludingAlpha() throws {
        let (window, gallery) = fixture()
        defer {
            gallery.stage.clear()
            window.close()
        }
        gallery.choose(.colors)
        window.layoutIfNeeded()
        let section = try #require(gallery.stage.sections.first)
        #expect(section.preview.style == .page)
        let palette = try #require(section.example.view as? SystemColorTable)
        #expect(palette.table.numberOfRows == palette.entries.count)
        #expect(palette.table.tableColumns.count == 3)
        let board = NSPasteboard.withUniqueName()
        defer { board.releaseGlobally() }
        var backgrounds = Set<String>()
        for mode in [NSAppearance.Name.aqua, .darkAqua] {
            window.appearance = NSAppearance(named: mode)
            window.layoutIfNeeded()
            backgrounds.insert(try #require(palette.hex(0)))
            for index in palette.entries.indices {
                let hex = try #require(palette.hex(index))
                #expect(hex.hasPrefix("#") && [7, 9].contains(hex.count))
                palette.copy(index, to: board)
                #expect(board.string(forType: .string) == hex)
                let cell = try #require(
                    palette.table.view(atColumn: 2, row: index, makeIfNecessary: true) as? NSTableCellView)
                #expect(cell.textField?.stringValue == hex)
                #expect(abs((cell.textField?.frame.midY ?? 0) - cell.bounds.midY) < 1)
            }
            #expect(palette.entries.indices.contains { palette.hex($0)?.count == 9 })
        }
        #expect(backgrounds.count == 2)
        for width: CGFloat in [340, 760] {
            palette.setFrameSize(.init(width: width, height: palette.height))
            palette.layoutSubtreeIfNeeded()
            #expect(palette.table.tableColumns[1].isHidden == (width == 340))
            #expect(palette.table.tableColumns.filter { !$0.isHidden }.reduce(0) { $0 + $1.width } == width)
        }
    }

    @Test func symbolsPageShowsAllResourcesAndSupportsNativeWeights() throws {
        let (window, gallery) = fixture()
        defer { window.close() }
        #expect(Catalog.componentID("harness-symbols") == "symbols")
        #expect(ComponentStory.symbols.title == "Symbols")
        #expect(ComponentStory.symbols.variants == ["Harnesses"])
        for symbol in HarnessSymbol.allCases {
            for name in [symbol.title, symbol.rawValue] + symbol.aliases {
                #expect(Catalog.matching(name).flatMap(\.leaves).contains { $0.id == "symbols" })
            }
        }
        gallery.choose(.symbols)
        let view = try #require(gallery.stage.sections.first?.example.view as? SymbolBrowser)
        let icons = view.subviews.compactMap { $0 as? NSImageView }
        #expect(
            icons.count == HarnessSymbol.allCases.count * 4 && icons.allSatisfy { $0.image?.isTemplate == true })
        window.layoutIfNeeded()
        #expect(view.find(SegmentPicker.self) == nil)
        let weight = try #require(gallery.picker)
        let toolbar = try #require(window.toolbar)
        let item = try #require(toolbar.items.last)
        #expect(item.view === weight && item.label == "Weight" && gallery.inspectorToggle.isHidden)
        #expect(!weight.isDescendant(of: gallery))
        #expect(!weight.pullsDown && weight.accessibilityLabel() == "Weight")
        #expect(weight.titleOfSelectedItem == "Regular")
        #expect(
            weight.itemTitles == [
                "Ultralight", "Thin", "Light", "Regular", "Medium", "Semibold", "Bold", "Heavy", "Black",
            ])
        let first = try #require(icons.last?.image)
        let frame = weight.frame
        for i in weight.itemTitles.indices {
            weight.selectItem(at: i)
            #expect(weight.sendAction(weight.action, to: weight.target))
            window.layoutIfNeeded()
            #expect(weight.frame == frame && icons.allSatisfy { $0.image != nil })
        }
        let heavy = try #require(icons.last?.image)
        #expect(heavy.size.width > first.size.width)

        // Exercise the smallest supported preview and the widest weight.
        view.setFrameSize(NSSize(width: gallery.stage.sections[0].example.widths.lowerBound, height: view.height))
        view.layoutSubtreeIfNeeded()
        for icon in icons {
            let size = try #require(icon.image?.size)
            #expect(view.bounds.contains(icon.frame))
            #expect(size.width <= icon.frame.width && size.height <= icon.frame.height)
        }
        for label in view.subviews.compactMap({ $0 as? NSTextField }) where label.isSelectable {
            #expect(label.fittingSize.width <= label.frame.width)
        }
        gallery.choose(.transcript)
        #expect(gallery.picker == nil && !gallery.inspectorToggle.isHidden)
        #expect(!toolbar.items.contains(item))
    }

    @Test func pickingABranchDoesNotExposeTheCodeButtonUnderTheMenu() throws {
        let (window, gallery) = fixture()
        defer { window.close() }
        gallery.choose(.combo)
        gallery.stage.reveal(0)
        window.layoutIfNeeded()
        let section = try #require(gallery.stage.sections.first)
        let picker = try #require(section.example.view.find(ComboBox.self))
        let source = try #require(section.code)
        let toggle = source.toggle
        toggle.toolTip = "Reveal Swift source"
        let point = toggle.convert(CGPoint(x: toggle.bounds.midX, y: toggle.bounds.midY), to: nil)
        #expect(toggle.receivesHover(at: point))
        try #require(picker.sendAction(picker.action, to: picker.target))
        #expect(picker.panel.convert(picker.panel.bounds, to: nil).contains(point))
        #expect(picker.panel.receivesHover(at: point) && !toggle.receivesHover(at: point))
        #expect(toggle.toolTip == nil && toggle.isEnabled)
        #expect(source.copyButton.toolTip == "Copy Swift code")
        picker.dismiss()
        #expect(toggle.toolTip == "Reveal Swift source" && toggle.receivesHover(at: point))
    }

    @Test func scrollingTheGuideClosesAnOffscreenPicker() throws {
        let (window, gallery) = fixture()
        defer { window.close() }
        gallery.choose(.combo)
        let stage = gallery.stage
        let button = try #require(stage.sections[1].example.view.find(ComboBox.self))
        #expect(button.sendAction(button.action, to: button.target))
        #expect(button.isAccessibilityExpanded() && button.panel.window === window)
        stage.reveal(4)
        #expect(!button.isAccessibilityExpanded() && button.panel.window == nil)
        stage.reveal(0)
        #expect(button.sendAction(button.action, to: button.target))
        #expect(button.isAccessibilityExpanded())
        gallery.choose(.symbols)
        #expect(!button.isAccessibilityExpanded() && button.panel.window == nil)
    }

    @Test func comboExamplesUseTheLivePickers() throws {
        let (window, gallery) = fixture()
        defer {
            gallery.stage.clear()
            window.close()
        }
        #expect(ComponentStory.combo.title == "Combobox")
        #expect(Catalog.componentID("combo-box") == ComponentStory.combo.id)
        for query in ["combobox", "combo box", "combo-box"] {
            #expect(Catalog.matching(query).flatMap(\.leaves).contains { $0.id == "combobox" })
        }
        gallery.choose(.combo)
        let example = try #require(gallery.stage.sections.first?.example)
        let button = try #require(example.view.subviews.compactMap { $0 as? ComboBox }.first)
        let pickers = example.view.subviews.compactMap { $0 as? ComboBox }
        let host = try #require(pickers.last)
        #expect(pickers.count == 2)
        #expect(host.panel.intrinsicContentSize.width < button.panel.intrinsicContentSize.width)
        host.choose(Host.mini.rawValue)
        #expect(host.selectedID == Host.mini.rawValue)
        button.choose("release")
        #expect(button.selectedID == "release" && button.title == "release")
        let alignments = gallery.stage.sections[1].example.view.subviews.compactMap { $0 as? ComboBox }
        #expect(alignments.map(\.placement.alignment) == [.leading, .center, .trailing])
        for box in alignments {
            let label = box.title
            box.choose("release")
            #expect(box.selectedID == "release" && box.title == label)
        }
        let cases = [
            ("", "searchable", "feature/searchable-pickers"), ("lil", "mux", "lil-mux"),
            ("offline", "mini", Host.mini.rawValue),
        ]
        var previousHeight = CGFloat.greatestFiniteMagnitude
        for (index, (query, searchText, result)) in cases.enumerated() {
            gallery.choose(.combo, section: index + 2)
            let root = gallery.stage.sections[index + 2].example.view
            let panel = try #require(root.find(ComboPanel.self))
            #expect(panel.query == query)
            #expect(panel.bounds.size == panel.intrinsicContentSize && panel.bounds.height < previousHeight)
            previousHeight = panel.bounds.height
            panel.focusSearch()
            let search = try #require(panel.find(NSSearchField.self))
            let editor = try #require(search.currentEditor() as? NSTextView)
            editor.selectAll(nil)
            editor.insertText(searchText, replacementRange: editor.selectedRange())
            #expect(panel.query == searchText)
            editor.doCommand(by: #selector(NSResponder.insertNewline(_:)))
            #expect(gallery.stage.sections[index + 2].feedback.stringValue == result)
            #expect(button.title == "release" && host.selectedID == Host.mini.rawValue)
        }
    }

    @Test func weightsLeaveSidebarControlsAndInspectorClickable() throws {
        let (window, gallery) = fixture()
        defer { window.close() }
        let split = try #require(gallery.subviews.compactMap { $0 as? PanelDivider }.first)
        func checkHit(_ view: NSView) {
            let middle = CGPoint(x: view.bounds.midX, y: view.bounds.midY)
            #expect(view.receivesHover(at: view.convert(middle, to: nil)))
        }
        for width in [CGFloat(820), 1220] {
            window.setContentSize(.init(width: width, height: 770))
            gallery.choose(.symbols)
            split.resize(344)
            window.layoutIfNeeded()
            let weight = try #require(gallery.picker)
            checkHit(weight)
            #expect(weight.convert(weight.bounds, to: gallery).minX > gallery.bounds.midX)
            checkHit(gallery.toggle)
            let point = CGPoint(x: split.bounds.midX, y: gallery.toggle.frame.midY)
            #expect(split.receivesHover(at: split.convert(point, to: nil)))
            gallery.choose(.transcript)
            window.layoutIfNeeded()
            if #available(macOS 26, *) {
                #expect(window.toolbar?.items.count == 1)
                #expect(window.toolbar?.items.first?.view === gallery.toolbarTitle)
            } else {
                #expect(window.toolbar?.items.isEmpty == true)
            }
            checkHit(gallery.inspectorToggle)
            checkHit(gallery.toggle)
            let visibleDivider = gallery.sidebarHidden ? gallery.inspectorDivider : split
            let grip = CGPoint(x: visibleDivider.bounds.midX, y: gallery.toggle.frame.midY)
            #expect(visibleDivider.receivesHover(at: visibleDivider.convert(grip, to: nil)))
        }
    }

    @Test func breadcrumbCentersTheChevronBetweenTheLabelsAtCapHeight() throws {
        let (window, gallery) = fixture()
        defer { window.close() }
        let views = gallery.toolbarTitle.subviews
        let chevron = try #require(views.compactMap { $0 as? NSImageView }.first)
        let labels = views.compactMap { $0 as? NSTextField }
        let group = try #require(labels.first)
        let title = try #require(labels.dropFirst().first)
        let pixel = 1 / window.backingScaleFactor
        for page in [ComponentStory.menu, .symbols, .transcript] {
            gallery.choose(page)
            window.layoutIfNeeded()
            let position = group.convert(group.bounds, to: gallery)
            #expect(position.minX == gallery.stage.frame.minX + 14)
            #expect(position.minY == gallery.backdrop.frame.midY - 9)
            let left = chevron.frame.minX - (group.frame.minX + group.fittingSize.width)
            let right = title.frame.minX - chevron.frame.maxX
            #expect(abs(left - right) <= pixel)
            for field in [group, title] {
                let font = try #require(field.font)
                let baseline = field.frame.minY + field.firstBaselineOffsetFromTop
                #expect(abs(chevron.frame.midY - (baseline - font.capHeight / 2)) <= pixel)
            }
        }
    }

    @Test func galleryUsesTheSameToolbarAndDraggableSplitAsTheClient() throws {
        let (window, gallery) = fixture()
        defer { window.close() }
        window.alphaValue = 0
        window.orderBack(nil)
        window.layoutIfNeeded()
        let inset = window.frame.height - window.contentLayoutRect.maxY
        #expect(window.toolbar?.displayMode == .iconOnly)
        #expect(gallery.stage.frame.minY == 0 && gallery.backdrop.frame.maxY == inset)
        #expect(gallery.stage.toolbarHeight == inset && gallery.stage.scroll.scrollerInsets.top == inset)
        #expect(gallery.toggle.frame.midY == inset / 2)
        let split = try #require(gallery.subviews.compactMap { $0 as? PanelDivider }.first)
        #expect(!window.isMovableByWindowBackground && !gallery.mouseDownCanMoveWindow)
        let initial = split.frame.midX
        let origin = window.frame.origin
        let frame = try #require(gallery.superview)
        func event(_ type: NSEvent.EventType, x: CGFloat) throws -> NSEvent {
            try #require(
                NSEvent.mouseEvent(
                    with: type, location: gallery.convert(.init(x: x, y: inset / 2), to: nil),
                    modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                    windowNumber: window.windowNumber,
                    context: nil, eventNumber: 0, clickCount: 1, pressure: 1))
        }
        let down = try event(.leftMouseDown, x: initial)
        try #require(frame.hitTest(frame.convert(down.locationInWindow, from: nil)) === split)
        try #require((window as? AppWindow)?.isTitleBarPress(down) == false)
        #expect(split.acceptsFirstMouse(for: down))
        window.sendEvent(down)
        window.sendEvent(try event(.leftMouseDragged, x: 323))
        window.sendEvent(try event(.leftMouseUp, x: 323))
        #expect(window.frame.origin == origin)
        window.layoutIfNeeded()
        #expect(split.frame.midX == 323 && gallery.backdrop.frame.minX == 323)
        split.reset()
        window.layoutIfNeeded()
        #expect(split.frame.midX == initial && gallery.backdrop.frame.minX == initial)
    }

    @Test func scrollingBehindTheBreadcrumbKeepsTheInspectorToggleAndLandingPosition() throws {
        let (window, gallery) = fixture()
        defer { window.close() }
        let stage = gallery.stage
        let bar = gallery.backdrop
        window.layoutIfNeeded()
        #expect(bar.frost.isHidden && !gallery.inspectorToggle.isHidden)
        stage.reveal(1)
        let section = stage.sections[1].view
        #expect(section.convert(section.bounds, to: gallery).minY == bar.frame.maxY + 20)
        #expect(stage.scroll.documentVisibleRect.minY > 0)
        if #available(macOS 26, *) {
            let item = try #require(window.toolbar?.visibleItems?.first)
            #expect(!window.titlebarAppearsTransparent && !item.isBordered)
            #expect(item.view === gallery.toolbarTitle)
            #expect(bar.usesSystemScrollEdge && bar.frost.isHidden)
            #expect(bar.separator.superview?.alphaValue == 0)
        } else {
            #expect(!bar.frost.isHidden && bar.separator.superview?.alphaValue == 1)
        }
        let toggle = gallery.inspectorToggle
        let point = toggle.convert(CGPoint(x: 14, y: toggle.bounds.midY), to: nil)
        #expect(toggle.receivesHover(at: point))
        let title = bar.convert(CGPoint(x: bar.bounds.midX, y: bar.bounds.midY), to: nil)
        #expect(!stage.scroll.receivesHover(at: title))
        gallery.choose(.menu)
        #expect(stage.scroll.documentVisibleRect.minY == 0 && bar.frost.isHidden)
    }

    @Test func completeCatalog() throws {
        let all = Catalog.all
        #expect(Set(all.map(\.id)).count == all.count)
        for entry in all {
            #expect(!entry.variants.isEmpty)
            #expect(Set(entry.variants).count == entry.variants.count)
            #expect(NSImage(systemSymbolName: entry.symbol, accessibilityDescription: nil) != nil)
        }
        let samples: [Block] = [
            .prompt(""), .reply(""), .code(file: "", source: ""), .activity(summary: "", detail: ""), .status(""),
        ]
        #expect(Set(ComponentStory.transcriptBlocks.map(\.id)) == Set(samples.map(\.exampleID)))
        for sample in samples {
            let path = Catalog.path(sample.exampleID)
            #expect(path.map(\.id) == ["Conversation", "transcript", sample.exampleID])
            let child = try #require(path.last?.story)
            #expect(child.make().view is BlockRow)
        }
    }

    @Test func sectionExamplesUseTheInteractiveSidebarAndResetIndependently() throws {
        let (window, gallery) = fixture()
        defer {
            gallery.stage.clear()
            window.close()
        }
        func sidebar(_ index: Int = 0) throws -> Sidebar {
            let view = gallery.stage.sections[index].example.view
            return try #require(view.subviews.first { $0 is Sidebar } as? Sidebar)
        }
        #expect(Catalog.path("sections").map(\.id) == ["Navigation", "sidebar", "sections"])
        gallery.choose(.sections)
        let custom = try sidebar()
        let scroll = try #require(custom.content.subviews.first { $0 is NSScrollView } as? NSScrollView)
        #expect(scroll.documentVisibleRect.minY == 0)
        #expect(custom.model.sections.map(\.name) == ["Side Projects", "Icebox"])
        #expect(custom.rows.contains { $0.item == .group(.pinned) })
        let section = try #require(custom.model.sections.first)
        let selected = try #require(custom.model.selected)
        #expect(custom.rows.contains { $0.item == .thread(selected) })
        custom.toggleGroup(.custom(section.id))
        #expect(!custom.rows.contains { $0.item == .thread(selected) })
        custom.organize(.remove(section.id))
        #expect(custom.model.sections.count == 1)
        gallery.stage.sections[0].resetButton?.invoke()
        let fresh = try sidebar()
        #expect(fresh !== custom && fresh.model.sections.count == 2)
        gallery.choose(.sections, section: 1)
        let archive = try sidebar(1)
        let archived = try #require(archive.model.current)
        #expect(archived.archived && archive.rows.contains { $0.archived })
        archive.organize(.archive(archived.id, false), reveal: archived.id)
        #expect(archive.model.current?.archived == false)
        #expect(archive.rows.contains { $0.item == .thread(archived.id) })
        gallery.choose(.sections, section: 2)
        let hosts = try sidebar(2)
        #expect(hosts.arrangement.grouping == .host && hosts.model.sections.isEmpty)
        #expect(hosts.model.current?.draft.identity.host == .mini)
        for host in Host.allCases {
            #expect(hosts.rows.contains { $0.item == .group(.host(host.rawValue)) })
        }
    }

    @Test func pagesKeepEverySectionInReadingOrderAtBothWindowSizes() throws {
        let (window, gallery) = fixture()
        defer {
            gallery.stage.clear()
            window.close()
        }
        let stage = gallery.stage
        for size in [CGSize(width: 1220, height: 870), CGSize(width: 820, height: 550)] {
            window.setContentSize(size)
            var columns: [CGFloat: CGRect] = [:]
            for story in Catalog.all {
                gallery.choose(story)
                window.layoutIfNeeded()
                let stress = story.id == ComponentStory.stress.id
                #expect(gallery.navigator.current == story.id)
                #expect(stage.sections.count == (stress ? 1 : story.variants.count))
                let headings = stage.sections.map { $0.heading.stringValue }
                let contents = gallery.inspector.list.items.map(\.title)
                #expect(contents == (headings.count > 1 ? headings : []))
                #expect(gallery.inspectorToggle.isHidden == contents.isEmpty)
                #expect(gallery.inspector.isHidden == contents.isEmpty)
                #expect(gallery.inspectorDivider.isHidden == contents.isEmpty)
                #expect(stage.streams.isHidden == !stress)
                let page = try #require(stage.scroll.documentView)
                #expect(page.frame.width <= stage.scroll.contentSize.width)
                #expect(stage.scroll.documentVisibleRect.minY == 0)
                let column = try #require(stage.sections.first?.view.superview)
                if let commonColumn = columns[page.bounds.width] {
                    #expect(column.frame.minX == commonColumn.minX, "Shifted \(story.id)")
                    #expect(column.frame.width == commonColumn.width, "Different width for \(story.id)")
                } else {
                    columns[page.bounds.width] = column.frame
                    #expect(abs(column.frame.midX - page.bounds.midX) <= 0.5)
                    if page.bounds.width >= 908 { #expect(column.frame.width == ComponentExample.columnWidth) }
                }
                var last: CGFloat = 0
                for (index, section) in stage.sections.enumerated() {
                    let key = "\(story.id) / \(story.variants[index]) at \(size.width)"
                    let sample = section.example
                    let view = sample.view
                    #expect(view.window === window && !view.isHiddenOrHasHiddenAncestor, "Missing view for \(key)")
                    #expect(section.view.frame.minY >= last, "Overlapping sections for \(key)")
                    #expect(section.view.frame.maxY <= page.bounds.maxY, "Clipped section for \(key)")
                    last = section.view.frame.maxY
                    #expect(view.frame.width >= sample.widths.lowerBound, "Small width for \(key)")
                    #expect(view.frame.width <= sample.widths.upperBound, "Excess width for \(key)")
                    #expect(view.frame.height.isFinite && view.frame.height > 0, "Invalid height for \(key)")
                    let frame = section.preview
                    let reference = ["symbols", "colors", "typography", "benchmarks"].contains(story.id)
                    let windowExample = ["panels", "settings", "welcome", "divider", "surfaces"].contains(story.id)
                    let style: ExampleFrame.Style = windowExample ? .window : (stress || reference ? .page : .card)
                    #expect(frame.style == style, "\(key)")
                    #expect(section.view.frame.minX == 0 && section.view.frame.width == column.frame.width)
                    #expect(view.isDescendant(of: frame))
                    if story.id == "divider" || story.id == "surfaces" {
                        let code = try #require(section.code)
                        let live = CGRect(x: 0, y: 0, width: frame.bounds.width, height: code.frame.minY)
                        #expect(view.frame == live)
                        #expect(frame.layer?.masksToBounds == true)
                    } else if windowExample {
                        let viewport = try #require(view.enclosingScrollView)
                        #expect(viewport.frame == frame.bounds, "\(key)")
                        #expect(frame.bounds.width == min(column.frame.width, sample.widths.upperBound))
                        #expect(abs(frame.frame.midX - column.bounds.midX) <= 0.5)
                        #expect(view.frame.height == frame.bounds.height)
                        #expect(frame.layer?.masksToBounds == true)
                    } else {
                        #expect(frame.frame.width == section.view.bounds.width)
                    }
                    if reference {
                        #expect(view.frame == frame.bounds, "\(key)")
                        #expect(frame.layer?.borderWidth == 0)
                    }
                    if style == .card {
                        let content = view.convert(view.visibleRect, to: frame)
                        let padding: CGFloat = frame.frame.width < 580 ? 16 : 24
                        let inner = frame.bounds.insetBy(dx: padding, dy: padding)
                        let sampleFrame = view.convert(view.bounds, to: frame)
                        #expect(sampleFrame.minY >= inner.minY && sampleFrame.maxY <= inner.maxY, "\(key)")
                        if sampleFrame.width <= inner.width {
                            #expect(inner.contains(sampleFrame), "\(key)")
                        } else {
                            #expect(view.enclosingScrollView?.hasHorizontalScroller == true, "\(key)")
                            #expect(content.isEmpty || inner.contains(content), "\(key)")
                        }
                    }
                    let rect = view.convert(view.bounds, to: section.view)
                    #expect(rect.minY >= 0 && rect.maxY <= section.view.bounds.maxY, "Clipped frame for \(key)")
                    if rect.width > section.view.bounds.width {
                        #expect(view.enclosingScrollView?.hasHorizontalScroller == true)
                    }
                    stage.reveal(index)
                    #expect(view.visibleRect.intersects(view.bounds), "Could not reach \(key)")
                }
                page.scrollToVisible(CGRect(x: 0, y: last - 1, width: 1, height: 1))
                #expect(stage.scroll.documentVisibleRect.maxY >= last)
            }
        }
    }

    @Test func nativeControlsAndIndependentButtonSections() throws {
        let (window, gallery) = fixture()
        defer {
            gallery.stage.clear()
            window.close()
        }
        #expect(window.appearance == nil)
        #expect(window.initialFirstResponder === gallery.navigator.list)
        #expect(gallery.navigator.list.items.first?.role == .heading)
        #expect(gallery.navigator.search.focusRingType != .none)
        gallery.choose(.buttons)
        let sections = gallery.stage.sections
        #expect(sections.map { $0.heading.stringValue } == ComponentStory.buttons.variants)
        #expect(gallery.find(NSSlider.self) == nil)
        #expect(gallery.stage.frame.maxY == gallery.bounds.maxY)
        func tools(_ section: ButtonSection) throws -> [ActionButton] {
            let index = try #require(ButtonSection.supported.firstIndex(of: section))
            return sections[index].example.view.subviews.compactMap { $0 as? ActionButton }
        }
        let actions = try #require(try tools(.actions).first)
        let icons = try #require(try tools(.icons).first)
        let disabled = try #require(try tools(.disabled).first)
        actions.performClick(nil)
        #expect(actions.title == "Stop" && icons.icon == "play.fill")
        #expect(sections.first { $0.heading.stringValue == "Actions" }?.feedback.stringValue == "Running")
        #expect(sections.first { $0.heading.stringValue == "Icon buttons" }?.feedback.stringValue.isEmpty == true)
        icons.performClick(nil)
        #expect(icons.icon == "stop.fill" && !disabled.isEnabled)
        #expect(
            sections.first { $0.heading.stringValue == "Disabled buttons" }?.feedback.stringValue.isEmpty == true)

        let primary = try tools(.primary)
        let ghost = try tools(.ghost)
        #expect(ghost.count == 3 && ghost.allSatisfy(\.showsBorderOnlyWhileMouseInside))
        let pin = try #require(ghost.first { $0.icon == "pin" })
        let original = pin.frame
        pin.performClick(nil)
        #expect(pin.title == "Unpin" && pin.frame == original)
        ghost.last?.performClick(nil)
        #expect(pin.title == "Pin" && pin.accessibilityLabel() == "Pin")
        let save = try #require(primary.last)
        #expect(save.bezelColor == .controlAccentColor && !save.hasDestructiveAction)
        save.performClick(nil)
        #expect(save.title == "Saved" && save.icon == "checkmark")
        let delete = try #require(try tools(.destructive).last)
        #expect(delete.hasDestructiveAction && delete.bezelColor == .systemRed)
        delete.performClick(nil)
        #expect(delete.title == "Restore" && !delete.hasDestructiveAction && delete.bezelColor == nil)
        #expect(delete.accessibilityLabel() == "Restore")
        delete.performClick(nil)
        #expect(delete.title == "Delete" && delete.hasDestructiveAction && delete.bezelColor == .systemRed)
        #expect(save.title == "Saved")
        primary.first?.performClick(nil)
        #expect(save.title == "Save" && save.icon.isEmpty)
        if #available(macOS 26, *) {
            let glass = try tools(.glass)
            #expect(glass.count == 2 && glass.allSatisfy { $0.bezelStyle == .glass })
            #expect(glass.first?.borderShape == .capsule && glass.last?.borderShape == .circle)
            glass.first?.performClick(nil)
            glass.last?.performClick(nil)
            #expect(glass.first?.title == "Following" && glass.last?.icon == "pin.fill")
            #expect(glass.last?.accessibilityLabel() == "Unpin")
        }
        if #available(macOS 26, *) {
            #expect(gallery.toggle.bezelStyle == .glass && gallery.toggle.borderShape == .circle)
            #expect(gallery.inspectorToggle.bezelStyle == .glass && gallery.inspectorToggle.borderShape == .circle)
            let buttons = gallery.toolbarControls.compactMap { $0 as? ToolbarPanelButton }
            #expect(buttons == [gallery.toggle, gallery.inspectorToggle])
        }
    }

    @Test func sidebarSearchUsesTheLargeSystemFieldAndKeepsKeyboardFocus() throws {
        let (window, gallery) = fixture()
        defer {
            gallery.stage.clear()
            window.close()
        }
        let tree = gallery.navigator
        let field = tree.search
        let native = NSSearchField()
        native.controlSize = .large
        for width: CGFloat in [920, 1240] {
            window.setContentSize(CGSize(width: width, height: 760))
            gallery.focusSearch()
            window.layoutIfNeeded()
            #expect(!gallery.sidebarHidden && !tree.isHidden)
            let rect = field.convert(field.bounds, to: gallery)
            #expect(rect.minX == 10 && rect.maxX == tree.bounds.width - 10)
            #expect(rect.minY == ToolbarLayout(in: window).height + 9)
            #expect(rect.height == native.fittingSize.height)
            #expect(tree.list.frame == tree.bounds)
            let first = try #require(tree.list.items.first)
            let row = try #require(tree.list.rect(for: first.id))
            #expect(row.minY == rect.maxY + 8)
        }
        #expect(field.placeholderString == "Search")
        #expect(field.accessibilityLabel() == "Search components")
        gallery.focusSearch()
        let editor = try #require(field.currentEditor() as? NSTextView)
        editor.insertText("transcript code", replacementRange: editor.selectedRange())
        #expect(window.firstResponder === editor && tree.firstResult?.id == "code")
        editor.doCommand(by: #selector(NSResponder.insertNewline(_:)))
        #expect(gallery.story.id == "code" && window.firstResponder === tree.list)
    }

    @Test func sidebarScrollsUnderSearchAndRevealsTheLastRowWithPadding() throws {
        let (window, gallery) = fixture(width: 840, height: 560)
        defer {
            gallery.stage.clear()
            window.close()
        }
        let tree = gallery.navigator
        let list = tree.list
        list.animationsEnabled = false
        gallery.choose(.surfaces)
        gallery.focusSearch()
        window.layoutIfNeeded()
        let field = tree.search.convert(tree.search.bounds, to: list)
        let last = try #require(list.rect(for: ComponentStory.surfaces.id))
        #expect(list.documentVisibleRect.maxY == last.maxY + 10)
        #expect(list.documentVisibleRect.minY > field.maxY)
        #expect(list.hitTest(list.convert(CGPoint(x: 14, y: 20), to: list.superview)) == nil)
        let scrolled = list.contentView.bounds.minY
        let covered = try #require(
            list.items.first { item in
                guard let rect = list.rect(for: item.id) else { return false }
                return rect.minY > scrolled && rect.maxY < scrolled + field.maxY
            })
        let hiddenRow = try #require(list.row(for: covered.id))
        #expect(hiddenRow.convert(hiddenRow.bounds, to: list).maxY < field.maxY)
        #expect(!((list.accessibilityVisibleChildren() as? [NSView]) ?? []).contains(hiddenRow))
        list.reveal(covered.id)
        #expect(hiddenRow.convert(hiddenRow.bounds, to: list).minY == field.maxY + 8)
        #expect(tree.search.convert(tree.search.bounds, to: list) == field)
        tree.filter("surfaces")
        window.layoutIfNeeded()
        #expect(list.documentVisibleRect.minY == 0)
        #expect(list.documentView?.frame.height == list.contentSize.height)
    }

    @Test func nestedSearchAndSelection() throws {
        let (window, gallery) = fixture()
        defer {
            gallery.stage.clear()
            window.close()
        }
        let tree = gallery.navigator
        tree.filter("TrAnScRiPt code")
        #expect(tree.sections.flatMap(\.leaves).map(\.id) == ["transcript", "code"])
        #expect(tree.firstResult?.id == "code")
        let code = try #require(Catalog.path("code", nodes: tree.sections).last)
        #expect(tree.list.row(for: code.id) != nil)
        tree.list.activate(code.id)
        #expect(gallery.story.id == "code")
        gallery.navigate(1)
        #expect(gallery.story.id == "transcript")
        tree.filter("no-component-matches")
        #expect(tree.firstResult == nil)
        tree.filter("")
        tree.filter("multilingual")
        #expect(tree.firstResult?.id == "prompt")
        tree.filter("tooltips")
        #expect(tree.firstResult?.id == "tooltips")
        tree.filter("palette")
        #expect(tree.firstResult?.id == "palette")
        tree.filter("")
        let parent = try #require(Catalog.path("transcript").last)
        tree.list.disclose(parent.id)
        #expect(tree.list.row(for: "prompt") == nil)
        tree.filter("prompt")
        #expect(tree.list.row(for: "prompt") != nil)
        tree.filter("")
        #expect(tree.list.row(for: "prompt") == nil)
        gallery.choose(.transcriptBlocks[1])
        #expect(tree.list.row(for: "prompt") != nil)
        #expect(tree.list.selectedID == "reply")
        tree.list.disclose("Conversation")
        #expect(tree.list.row(for: "transcript") == nil)
        tree.list.disclose("Conversation")
        #expect(tree.list.row(for: "transcript") != nil)
        #expect(gallery.story.id == "reply")
        gallery.navigate(-1)
        #expect(gallery.story.id == "prompt")
    }

    @Test func searchAndResetLeaveDraftsInOtherExamplesUntouched() throws {
        let (window, gallery) = fixture(width: 820, height: 550)
        defer {
            gallery.stage.clear()
            window.close()
        }
        gallery.choose(.composer)
        let stage = gallery.stage
        let composer = try #require(stage.sections[1].example.view.find(Composer.self))
        let original = composer.editor.string
        #expect(!original.isEmpty)
        composer.editor.string = "Edited locally."
        composer.editor.didChangeText()
        gallery.navigator.filter("composer disconnected")
        let target = try #require(gallery.navigator.firstResult)
        gallery.navigator.onChoose(target)
        #expect(stage.sections[3].example.view.visibleRect.intersects(stage.sections[3].example.view.bounds))
        #expect(stage.sections[1].example.view.find(Composer.self) === composer)
        #expect(composer.editor.string == "Edited locally.")
        let position = stage.scroll.documentVisibleRect.origin
        #expect(position.y > 0)
        let last = stage.sections[3].example
        let resetLast = try #require(stage.sections[3].resetButton)
        resetLast.performClick(nil)
        gallery.layoutSubtreeIfNeeded()
        #expect(stage.sections[3].example !== last)
        #expect(stage.sections[1].example.view.find(Composer.self) === composer)
        #expect(composer.editor.string == "Edited locally.")
        #expect(stage.scroll.documentVisibleRect.origin == position)
        stage.reveal(1)
        #expect(window.makeFirstResponder(composer.editor))
        #expect(stage.resetTarget === stage.sections[1].resetButton)
        let draftPosition = stage.scroll.documentVisibleRect.origin
        stage.resetTarget?.performClick(nil)
        let reset = try #require(stage.sections[1].example.view.find(Composer.self))
        #expect(reset !== composer)
        #expect(reset.editor.string == original)
        #expect(stage.scroll.documentVisibleRect.origin == draftPosition)
        #expect(stage.sections[3].example.view.find(Composer.self) != nil)
    }

    @Test func streamStartsOnScrollAndPaletteDoesNotStealFocus() throws {
        let (window, gallery) = fixture(width: 820, height: 550)
        defer {
            gallery.stage.clear()
            window.close()
        }
        gallery.choose(.playback)
        let stage = gallery.stage
        let streaming = stage.sections[1].example
        #expect(streaming.onFirstDisplay != nil)
        stage.reveal(1)
        #expect(streaming.view.visibleRect.intersects(streaming.view.bounds) && streaming.onFirstDisplay == nil)
        stage.reveal(0)
        stage.reveal(1)
        #expect(streaming.onFirstDisplay == nil)
        let list = gallery.navigator.list
        #expect(window.makeFirstResponder(list))
        gallery.choose(.palette)
        #expect(window.firstResponder === list)
        for section in stage.sections {
            let palette = try #require(section.example.view.find(CommandPalette.self))
            #expect(!palette.isHidden)
        }
    }

    @Test func switchingExamplesStopsTheOldSession() throws {
        let (window, gallery) = fixture()
        defer {
            gallery.stage.clear()
            window.close()
        }
        gallery.choose(.playback, section: 1)
        let previous = { [weak sample = gallery.stage.sections[1].example] in sample }
        var stopped = 0
        let cancel = try #require(previous()?.stop)
        previous()?.stop = {
            cancel()
            stopped += 1
        }
        gallery.choose(.buttons)
        #expect(stopped == 1)
        #expect(previous() == nil)
        for item in Catalog.all {
            gallery.choose(item)
            let released = gallery.stage.sections.map { section in
                { [weak sample = section.example] in sample == nil }
            }
            if item.id != ComponentStory.stress.id {
                for (index, section) in gallery.stage.sections.enumerated() {
                    section.resetButton?.invoke()
                    #expect(released[index]() == (section.resetButton != nil), "Unexpected reset in \(item.title)")
                }
            }
            // A single page can contain both interactive and static samples.
            // Navigating away must release all of them, including the live scene.
            gallery.choose(item.id == ComponentStory.buttons.id ? .menu : .buttons)
            #expect(released.allSatisfy { $0() }, "The gallery retained the previous \(item.title) example")
        }
        #expect(stopped == 1)
    }

    @Test func controlsAreInteractive() throws {
        let (window, gallery) = fixture()
        defer {
            gallery.stage.clear()
            window.close()
        }
        gallery.choose(try #require(Catalog.path("activity").last?.story))
        let row = try #require(gallery.stage.sections.first?.example.view as? BlockRow)
        let height = row.frame.height
        row.toggle()
        gallery.layoutSubtreeIfNeeded()
        #expect(row.frame.height > height)
        gallery.choose(.approval)
        let footer = try #require(gallery.stage.sections.first?.example.view.find(TurnFooter.self))
        footer.primary.performClick(nil)
        #expect(gallery.stage.sections[0].feedback.stringValue == "Approved once")
        gallery.choose(.approval, section: 1)
        let disconnected = try #require(gallery.stage.sections[1].example.view.find(TurnFooter.self))
        #expect(!disconnected.primary.isEnabled)
        disconnected.secondary.performClick(nil)
        #expect(gallery.stage.sections[1].feedback.stringValue == "Declined")
        gallery.choose(.failure)
        try #require(gallery.stage.sections.first?.example.view.find(TurnFooter.self)).primary.performClick(nil)
        #expect(gallery.stage.sections[0].feedback.stringValue == "Retry completed")
        gallery.choose(.changes)
        let changes = try #require(gallery.stage.sections.first?.example.view.find(ChangesView.self))
        let patch = changes.displayedPatch
        changes.choose(MockClient.existing.id)
        #expect(!patch.isEmpty && patch != changes.displayedPatch)
        gallery.choose(.buttons)
        let actions = try #require(gallery.stage.sections.first { $0.heading.stringValue == "Actions" })
        let button = try #require(actions.example.view.find(ActionButton.self))
        button.performClick(nil)
        #expect(actions.feedback.stringValue == "Running")
        gallery.choose(.tooltips)
        let tips = try #require(gallery.stage.sections.first?.example.view.subviews.compactMap { $0.toolTip })
        #expect(tips.count == 4)
    }

    @Test func tooltipExamplesUseTheSameRoundIconButtons() throws {
        _ = NSApplication.shared
        for story in [ComponentStory.buttons, .tooltips] {
            for i in story.variants.indices {
                let sample = story.make(i)
                let view = sample.view
                let w = sample.widths.lowerBound
                view.setFrameSize(CGSize(width: w, height: sample.height(width: w, available: 200)))
                view.layoutSubtreeIfNeeded()
                let icons = view.subviews.compactMap { $0 as? ActionButton }.filter { $0.title.isEmpty }
                if story.id == "tooltips" {
                    #expect(icons.count == 4)
                } else {
                    switch ButtonSection.supported[i] {
                    case .primary, .destructive: #expect(icons.isEmpty)
                    case .icons: #expect(icons.count == 3)
                    case .actions, .glass, .ghost, .disabled: #expect(icons.count == 1)
                    }
                }
                for icon in icons {
                    #expect(icon.controlSize == .large)
                    #expect(icon.frame.size == CGSize(width: 34, height: 34))
                    #expect(view.bounds.contains(icon.frame))
                    #expect(icon.toolTip?.isEmpty == false && icon.accessibilityLabel()?.isEmpty == false)
                    if #available(macOS 26, *) { #expect(icon.borderShape == .circle) }
                }
            }
        }
    }

    @Test func pagePaletteIncludesFoldedAndFilteredPagesWithoutDisturbingCurrentExample() throws {
        let (window, gallery) = fixture(width: 820, height: 550)
        defer {
            gallery.stage.clear()
            window.close()
        }
        let tree = gallery.navigator
        let palette = gallery.palette
        gallery.choose(.buttons)
        let first = try #require(gallery.stage.sections.first)
        tree.list.disclose("transcript")
        tree.filter("buttons")
        gallery.focusSearch()
        gallery.openPalette()
        #expect(!palette.isHidden && gallery.story.id == "buttons")
        #expect(palette.results.map(\.title) == Catalog.all.map(\.title))
        #expect(Catalog.path("palette").map(\.title) == ["Primitives", "Command Palette"])
        for page in Catalog.all {
            #expect(page.title.split(separator: " ").allSatisfy { $0.first?.isLowercase != true })
        }
        palette.filter("no matching results")
        palette.execute()
        #expect(palette.results.isEmpty && !palette.isHidden)
        palette.dismiss()
        #expect(tree.search.stringValue == "buttons")
        #expect(window.firstResponder === tree.search.currentEditor())
        #expect(gallery.stage.sections.first === first)
        gallery.openPalette()
        palette.filter("code")
        #expect(palette.results.first?.title == "Code Block")
        palette.execute()
        #expect(palette.isHidden && tree.search.stringValue.isEmpty)
        #expect(tree.list.selectedID == "code" && tree.list.row(for: "code") != nil)
        #expect(gallery.story.id == "code")
        gallery.openPalette()
        palette.filter("Primitives")
        #expect(palette.results.map(\.title) == Catalog.path("Primitives").first?.leaves.map(\.title))
        palette.move(1)
        let match = try #require(palette.results.dropFirst().first)
        palette.execute()
        #expect(gallery.story.title == match.title)
        gallery.openPalette()
        palette.filter("command palette no results")
        palette.execute()
        #expect(gallery.story.id == "palette")
        #expect(gallery.stage.sections.count == 3)
        #expect(gallery.stage.scroll.contentView.bounds.origin.y > 0)
        #expect(palette.isHidden)
    }

    @Test func keyboardPaletteAndHitTargets() throws {
        let (window, gallery) = fixture()
        defer {
            gallery.stage.clear()
            window.close()
        }
        gallery.choose(.palette)
        let palette = try #require(gallery.stage.sections.first?.example.view.find(CommandPalette.self))
        #expect(!palette.results.isEmpty)
        palette.filter("new thread")
        #expect(palette.results.map(\.title) == ["New thread"])
        palette.filter("sidebar")
        palette.move(1)
        let title = try #require(palette.results.dropFirst().first?.title)
        palette.execute()
        #expect(gallery.stage.sections[0].feedback.stringValue == title)
        #expect(palette.isHidden)
        gallery.openPalette()
        #expect(!gallery.palette.isHidden && palette.isHidden)
        gallery.openPalette()
        #expect(gallery.palette.isHidden)
        let frame = try #require(gallery.superview)
        let control = gallery.toggle
        let p = control.convert(CGPoint(x: control.bounds.midX, y: control.bounds.midY), to: frame.superview)
        #expect(frame.hitTest(p) === control)
        let position = gallery.toggle.frame
        #expect(position.minX == 90)
        gallery.toggleSidebar()
        gallery.layoutSubtreeIfNeeded()
        #expect(gallery.sidebarHidden)
        #expect(gallery.toggle.frame == position)
        gallery.focusSearch()
        #expect(!gallery.sidebarHidden)
    }
}

extension NSView {
    fileprivate func find<T: NSView>(_ type: T.Type) -> T? {
        if let view = self as? T { return view }
        for child in subviews {
            if let view = child.find(type) { return view }
        }
        return nil
    }
}

extension GalleryTests {
    @Test func previewWindowButtonsAreDecorativeAndStayBesideTheLiveToggle() throws {
        let (window, gallery) = fixture()
        defer {
            gallery.stage.clear()
            window.close()
        }
        for story in [ComponentStory.panels, .settings, .welcome] {
            gallery.choose(story)
            window.layoutIfNeeded()
            for section in gallery.stage.sections {
                let root = section.example.view
                let lights = try #require(root.find(ExampleWindowLights.self))
                let buttons = lights.subviews.compactMap { $0 as? NSButton }
                #expect(buttons.count == 3)
                #expect(!lights.isAccessibilityElement())
                for button in buttons {
                    #expect(!button.isEnabled && button.action == nil && button.refusesFirstResponder)
                    #expect(!button.isAccessibilityElement())
                    let center = CGPoint(x: button.bounds.midX, y: button.bounds.midY)
                    #expect(lights.hitTest(button.convert(center, to: lights.superview)) == nil)
                }
                if let content = root.find(Content.self) {
                    let toggle = content.sidebar.toggle
                    #expect(lights.frame.midY == toggle.frame.midY)
                    #expect(lights.frame.maxX < toggle.frame.minX)
                    let center = CGPoint(x: toggle.bounds.midX, y: toggle.bounds.midY)
                    #expect(content.hitTest(toggle.convert(center, to: content.superview)) === toggle)
                }
            }
        }
        gallery.choose(.toolbar)
        #expect(gallery.stage.sections.allSatisfy { $0.example.view.find(ExampleWindowLights.self) == nil })
    }

    @Test func embeddedToolbarGroupsKeepGlassAndIndependentSegmentTargets() throws {
        let (window, gallery) = fixture()
        defer {
            gallery.stage.clear()
            window.close()
        }
        for story in [ComponentStory.toolbar, .settings, .panels] {
            gallery.choose(story)
            window.layoutIfNeeded()
            let root = try #require(gallery.stage.sections.first?.example.view)
            let settings = story.id == ComponentStory.settings.id
            let control: NSSegmentedControl
            if settings {
                control = try #require(root.find(ToolbarHistoryButtons.self))
            } else {
                control = try #require(root.find(SidebarActions.self))
                #expect(root.find(ToolbarHistoryButtons.self) == nil)
            }
            let width: CGFloat = settings ? ToolbarHistoryButtons.width : SidebarActions.width
            if #available(macOS 26, *) {
                var ancestor = control.superview
                while let view = ancestor, !(view is NSGlassEffectView) { ancestor = view.superview }
                let glass = try #require(ancestor as? NSGlassEffectView)
                #expect(glass.bounds.size == CGSize(width: width, height: 36))
                #expect(control.cell?.isBordered == false)
                #expect(glass.contentView?.find(NSBox.self) == nil)
                if !settings {
                    let segments = try #require(
                        control.cell?.accessibilityChildren() as? [NSAccessibilityProtocol])
                    try #require(segments.count == 2)
                    for segment in segments {
                        #expect(abs(segment.accessibilityFrame().width - width / 2) <= 1)
                    }
                }
            }
            for x: CGFloat in [1, width / 4, 3 * width / 4, width - 1] {
                let point = control.convert(CGPoint(x: x, y: 18), to: root.superview)
                let hit = try #require(root.hitTest(point))
                #expect(hit === control || hit.isDescendant(of: control))
            }
        }
    }

    @Test func reusableControlsUseLiveInstancesAndResetIndependently() throws {
        let (window, gallery) = fixture()
        defer {
            gallery.stage.clear()
            window.close()
        }
        let stage = gallery.stage
        for story in [ComponentStory.groupedForm, .navigationList, .popper] {
            #expect(Catalog.path(story.id).map(\.id) == ["Primitives", story.id])
        }
        gallery.choose(.groupedForm)
        let first = try #require(stage.sections.first?.example.view as? GroupedForm)
        let toggle = try #require(first.find(NSSwitch.self))
        #expect(toggle.state == .on)
        toggle.performClick(nil)
        #expect(toggle.state == .off)
        gallery.stage.sections[0].resetButton?.invoke()
        #expect(stage.sections.first?.example.view.find(NSSwitch.self)?.state == .on)

        gallery.choose(.navigationList)
        let list = try #require(stage.sections.first?.example.view as? NavigationList<String>)
        list.onSelect("Calendar", .keyboard)
        #expect(list.selectedID == "Calendar")
        list.onDisclosure("projects")
        #expect(list.items.count == 2)
        list.onDisclosure("projects")
        #expect(list.items.count == 4 && list.selectedID == "Calendar")

        gallery.choose(.toolbar)
        let history = try #require(stage.sections.last?.example.view.find(ToolbarHistoryButtons.self))
        history.navigate(-1)
        #expect(!history.isEnabled(forSegment: 0) && history.isEnabled(forSegment: 1))
        history.navigate(1)
        history.navigate(1)
        #expect(history.isEnabled(forSegment: 0) && !history.isEnabled(forSegment: 1))

        gallery.choose(.popper)
        window.layoutIfNeeded()
        let button = try #require(stage.sections.first?.example.view as? ActionButton)
        button.invoke()
        let popper = try #require(gallery.find(Popper.self))
        let panel = try #require(popper.content as? ComboPanel)
        #expect(popper.isPresented && popper.placement.side == .below)
        panel.onSelect("Testing")
        #expect(!popper.isPresented && button.title == "Testing")
        button.invoke()
        gallery.choose(.settings)
        #expect(!popper.isPresented)
        #expect(stage.sections.first?.example.view.find(GroupedForm.self) != nil)
    }

    @Test func nativeWindowStoriesUseSharedControls() throws {
        let (window, gallery) = fixture()
        defer {
            gallery.stage.clear()
            window.close()
        }
        #expect(window.isOpaque && window.backgroundColor == .windowBackgroundColor)
        let side = try #require(gallery.find(MaterialPane.self))
        #expect(gallery.navigator === side && gallery.navigator.list.isDescendant(of: side.content))
        gallery.choose(.toolbar)
        let buttons = try #require(
            gallery.stage.sections.first?.example.view.subviews.compactMap { $0 as? ToolbarPanelButton })
        #expect(buttons.count == 2)
        for button in buttons {
            #expect(button.toolTip != nil && button.image != nil)
            button.invoke()
            #expect(gallery.stage.sections[0].feedback.stringValue == button.toolTip)
        }
        gallery.choose(.settings)
        let settings = try #require(gallery.stage.sections.first?.example.view as? SettingsContent)
        settings.select(.accounts)
        #expect(settings.find(AccountsView.self)?.isHiddenOrHasHiddenAncestor == false)
        gallery.stage.sections[0].resetButton?.invoke()
        #expect((gallery.stage.sections.first?.example.view as? SettingsContent)?.section == .general)
        gallery.choose(.panels, section: 1)
        let panels = try #require(gallery.stage.sections[1].example.view as? Content)
        #expect(panels.reviewing)
        let inspector = try #require(panels.changes)
        inspector.close.invoke()
        #expect(!panels.reviewing)
        gallery.choose(.panels, section: 2)
        let reduced = try #require(gallery.stage.sections[2].example.view as? Content)
        #expect(!reduced.preferences.panelAnimations)
        for story in [ComponentStory.sidebar, .changes] {
            gallery.choose(story)
            let example = try #require(gallery.stage.sections.first?.example.view)
            let panel = try #require(example.find(MaterialPane.self))
            let toggle = try #require(example.subviews.compactMap { $0 as? ToolbarPanelButton }.first)
            let pinned = toggle.frame
            toggle.invoke()
            gallery.layoutSubtreeIfNeeded()
            #expect(panel.isHidden && !toggle.isHiddenOrHasHiddenAncestor)
            #expect(toggle.frame == pinned)
            toggle.invoke()
            gallery.layoutSubtreeIfNeeded()
            #expect(!panel.isHidden)
        }
        #expect(!window.isVisible)
    }
}
