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
    let gallery = Gallery()
    window.contentView = gallery
    window.toolbarControls = gallery.toolbarControls
    window.initialFirstResponder = gallery.navigator.list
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
        app.bind(.hide, #selector(NSApplication.hide(_:)), title: "Hide Lil Code Playground")
        app.bind(.quit, #selector(NSApplication.terminate(_:)), title: "Quit Lil Code Playground")
        menu("Edit").bindEditing()
        let view = menu("View")
        view.bind(.find, #selector(search), target: self)
        view.bind(.palette, #selector(palette), target: self)
        view.bind(.previousExample, #selector(previous), target: self)
        view.bind(.nextExample, #selector(next), target: self)
        view.addItem(.separator())
        view.bind(.resetExample, #selector(reset), target: self)
        view.bind(.fit, #selector(fit), target: self)
        view.bind(.grid, #selector(grid), target: self)
        view.bind(.sidebar, #selector(sidebar), target: self)
        let windows = menu("Window")
        windows.bind(.close, #selector(NSWindow.performClose(_:)))
        windows.bind(.minimize, #selector(NSWindow.performMiniaturize(_:)))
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
