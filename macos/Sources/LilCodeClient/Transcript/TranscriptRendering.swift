import AppKit

extension Transcript {
    /// Row construction is shared by the app and the component guide. Closures
    /// capture stable IDs so actions still refer to the right item after a reflow.
    func render(_ row: Row, width: CGFloat) -> CGFloat {
        let id = row.id
        switch row.node.body {
        case .message(.reply(let text)) where plan.codex && id.turn != id.entry:
            let reply = mount(id) { MarkdownReply() }
            reply.open = { [weak self] link, sender in self?.open(link, from: sender) }
            reply.wrap = { [weak self] i in self?.toggleWrap(id.fence(i)) }
            reply.resized = { [weak self] in self?.position() }
            let indices = choices.wrapped.compactMap { key -> Int? in
                guard key.turn == id.turn, key.entry == id.entry, case .fence(let i) = key.part else { return nil }
                return i
            }
            reply.show(text, assets: assets, wraps: Set(indices), streaming: streaming && rows.last?.id == id)
            return reply.arrange(width: width)
        case .message(let block):
            let view = mount(id) { BlockRow() }
            view.toggle = { [weak self] in
                guard let self else { return }
                let open = choices.open[id] ?? false
                self.toggleLegacy(id, open: !open)
            }
            view.toggleWrap = { [weak self] in self?.toggleWrap(id) }
            view.setWrapped(choices.wrapped.contains(id))
            view.show(block, expanded: choices.open[id] ?? false)
            return view.arrange(width: width)
        case .line(let line):
            let view = mount(id) { ToolRow() }
            view.header.invoke = { [weak self] in self?.toggle(id) }
            let path = line.file
            view.openFile = { [weak view, weak self] in
                guard let path, let source = self?.assets.files[path], let view else { return }
                TranscriptPreview.file(path, source: source, from: view.file)
            }
            view.show(line, expanded: row.expanded, available: path.flatMap { assets.files[$0] } != nil)
            return line.child ? 33 : 23
        case .detail(let value, let child):
            return mount(id) { ToolDetail() }.arrange(value, child: child, width: width)
        case .images(let images):
            let strip = mount(id) { ImageStrip() }
            strip.moved = { [weak self] in self?.remember(id, offset: $0) }
            strip.preview = { item, image, sender in TranscriptPreview.image(image, name: item.name, from: sender)
            }
            strip.arrange(images, assets: assets, offset: choices.offsets[id] ?? 0, width: width)
            return 86
        case .actions(let source):
            let actions = mount(id) { AnswerActions() }
            actions.show(source, stopped: plan.stoppedTurns.contains(id.turn))
            return 26
        }
    }

    private func open(_ link: String, from sender: Reading) {
        switch assets.destination(link) {
        case .web(let url): NSWorkspace.shared.open(url)
        case .file(let key):
            guard let source = assets.files[key] else { return }
            TranscriptPreview.file(key, source: source, from: sender)
        case .image(let key):
            guard let image = assets.images[key]?() else { return }
            TranscriptPreview.image(image, name: key, from: sender)
        case nil: break
        }
    }
}
