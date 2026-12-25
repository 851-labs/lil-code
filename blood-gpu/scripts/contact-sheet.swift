import AppKit

// Puts pictures into one: contact-sheet OUT.png COLUMNS WIDTH PICTURE.png ... Each is named after its file.
let arguments = CommandLine.arguments
let columns = Int(arguments[2])!, width = CGFloat(Double(arguments[3])!)
let pictures = arguments.dropFirst(4).map { ($0, NSImage(contentsOfFile: $0)) }
let gap: CGFloat = 16, caption: CGFloat = 20
let first = pictures.compactMap { $0.1?.size }.first ?? NSSize(width: 1200, height: 780)
let height = (width * first.height / first.width).rounded()
let rows = (pictures.count + columns - 1) / columns
let size = NSSize(width: gap + CGFloat(columns) * (width + gap), height: gap + CGFloat(rows) * (height + caption + gap))
let bitmap = NSBitmapImageRep(
    bitmapDataPlanes: nil, pixelsWide: Int(size.width), pixelsHigh: Int(size.height), bitsPerSample: 8, samplesPerPixel: 4,
    hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
let context = NSGraphicsContext(bitmapImageRep: bitmap)!
NSGraphicsContext.current = context
context.imageInterpolation = .high
NSColor(white: 0.5, alpha: 1).setFill()
NSRect(origin: .zero, size: size).fill()
for (index, (path, image)) in pictures.enumerated() {
    let x = gap + CGFloat(index % columns) * (width + gap)
    let top = size.height - gap - CGFloat(index / columns) * (height + caption + gap)
    let name = URL(fileURLWithPath: path).deletingPathExtension().lastPathComponent + (image == nil ? " is missing" : "")
    name.draw(at: NSPoint(x: x, y: top - caption + 4), withAttributes: [.font: NSFont.systemFont(ofSize: 12, weight: .medium), .foregroundColor: NSColor.white])
    image?.draw(in: NSRect(x: x, y: top - caption - height, width: width, height: height))
}
try bitmap.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: arguments[1]))
