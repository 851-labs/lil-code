// A compiled catalog can exist even when AppKit cannot resolve its symbols.
import AppKit

let url = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
guard let bundle = Bundle(url: url) else {
    throw CocoaError(.fileReadCorruptFile)
}
for path in CommandLine.arguments.dropFirst(2) {
    let name = URL(fileURLWithPath: path).deletingPathExtension().lastPathComponent
    guard let image = bundle.image(forResource: name), image.isTemplate, image.size.height > 0 else {
        FileHandle.standardError.write(Data("Cannot load packaged symbol \(name)\n".utf8))
        exit(1)
    }
}
