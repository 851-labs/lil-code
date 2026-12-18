import AppKit
import LilCode

@MainActor
func galleryWindow(size: CGSize, story: ComponentStory) -> (NSWindow, Gallery) {
    let window = AppWindow(
        contentRect: CGRect(origin: .zero, size: size),
        styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
        backing: .buffered, defer: false)
    window.isReleasedWhenClosed = false
    window.minSize = CGSize(width: 820, height: 550)
    window.titleVisibility = .hidden
    window.toolbarStyle = .unified
    window.toolbar = NSToolbar(identifier: "LilCodePlayground")
    window.titlebarAppearsTransparent = true
    window.titlebarSeparatorStyle = .none
    window.isMovableByWindowBackground = true
    window.isOpaque = false
    window.backgroundColor = .clear
    let gallery = Gallery()
    window.contentView = gallery
    window.toolbarControls = gallery.toolbarControls
    window.initialFirstResponder = gallery.navigator.outline
    gallery.needsLayout = true
    gallery.layoutSubtreeIfNeeded()
    gallery.choose(story)
    gallery.layoutSubtreeIfNeeded()
    return (window, gallery)
}

@MainActor
final class PlaygroundApp: NSObject, NSApplicationDelegate {
    private var window: NSWindow!
    private var gallery: Gallery!
    let start: ComponentStory

    init(start: ComponentStory) { self.start = start }

    func applicationDidFinishLaunching(_ notification: Notification) {
        let screen = NSScreen.main?.visibleFrame.size ?? CGSize(width: 1440, height: 900)
        let size = CGSize(
            width: min(1230, max(820, screen.width - 64)), height: min(890, max(550, screen.height - 60)))
        (window, gallery) = galleryWindow(size: size, story: start)
        menus()
        window.center()
        window.makeKeyAndOrderFront(nil)
        NSApp.activate()
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }
    func applicationWillTerminate(_ notification: Notification) { gallery?.stage.clear() }

    private func menus() {
        let bar = NSMenu()
        func menu(_ title: String) -> NSMenu {
            let item = bar.addItem(withTitle: title, action: nil, keyEquivalent: "")
            let result = NSMenu(title: title)
            item.submenu = result
            return result
        }
        let app = menu("Lil Code Playground")
        app.addItem(
            withTitle: "About Lil Code Playground",
            action: #selector(NSApplication.orderFrontStandardAboutPanel(_:)), keyEquivalent: "")
        app.addItem(.separator())
        app.addItem(
            withTitle: "Hide Lil Code Playground", action: #selector(NSApplication.hide(_:)), keyEquivalent: "h")
        app.addItem(
            withTitle: "Quit Lil Code Playground", action: #selector(NSApplication.terminate(_:)),
            keyEquivalent: "q")
        let edit = menu("Edit")
        edit.addItem(withTitle: "Undo", action: Selector(("undo:")), keyEquivalent: "z")
        edit.addItem(withTitle: "Redo", action: Selector(("redo:")), keyEquivalent: "Z")
        edit.addItem(.separator())
        edit.addItem(withTitle: "Cut", action: #selector(NSText.cut(_:)), keyEquivalent: "x")
        edit.addItem(withTitle: "Copy", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
        edit.addItem(withTitle: "Paste", action: #selector(NSText.paste(_:)), keyEquivalent: "v")
        edit.addItem(withTitle: "Select All", action: #selector(NSText.selectAll(_:)), keyEquivalent: "a")
        let view = menu("View")
        func entry(_ title: String, _ action: Selector, _ key: String) {
            view.addItem(withTitle: title, action: action, keyEquivalent: key).target = self
        }
        entry("Find Component…", #selector(search), "f")
        entry("Command Palette", #selector(palette), "k")
        entry("Previous Component", #selector(previous), "[")
        entry("Next Component", #selector(next), "]")
        view.addItem(.separator())
        entry("Reset Example", #selector(reset), "r")
        entry("Fit Preview", #selector(fit), "0")
        entry("Toggle Grid", #selector(grid), "g")
        entry("Toggle Sidebar", #selector(sidebar), "s")
        view.items.last?.keyEquivalentModifierMask = [.command, .control]
        let windows = menu("Window")
        windows.addItem(withTitle: "Close", action: #selector(NSWindow.performClose(_:)), keyEquivalent: "w")
        windows.addItem(
            withTitle: "Minimize", action: #selector(NSWindow.performMiniaturize(_:)), keyEquivalent: "m")
        windows.addItem(withTitle: "Zoom", action: #selector(NSWindow.performZoom(_:)), keyEquivalent: "")
        NSApp.windowsMenu = windows
        NSApp.mainMenu = bar
    }

    @objc private func search() { gallery.focusSearch() }
    @objc private func palette() { gallery.openPalette() }
    @objc private func previous() { gallery.navigate(-1) }
    @objc private func next() { gallery.navigate(1) }
    @objc private func reset() { gallery.resetPreview() }
    @objc private func fit() { gallery.stage.setWidth(nil) }
    @objc private func grid() { gallery.toggleGrid() }
    @objc private func sidebar() { gallery.toggleSidebar() }
}
