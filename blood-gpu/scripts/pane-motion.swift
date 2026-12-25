import CoreMedia
import CoreVideo
import Foundation
import ScreenCaptureKit

// Compares native glass with the Metal content around it, in the frames the screen shows.
// playground --probe draws a tinted panel on black with a red mark 6 points outside each edge.
// Usage: swiftc -O scripts/pane-motion.swift -o build/pane-motion && build/pane-motion PID SECONDS [FRAMES.csv]
// Run it with the window in view: macOS draws a covered window less often, and then the numbers say less.
struct Shot { var time = 0.0, metal = [Double](), glass = [Double]() }

final class Recorder: NSObject, SCStreamOutput {
    var shots: [Shot] = [], blank = 0
    let scale: Int
    init(scale: Int) { self.scale = scale }

    func stream(_ stream: SCStream, didOutputSampleBuffer sample: CMSampleBuffer, of type: SCStreamOutputType) {
        guard let buffer = CMSampleBufferGetImageBuffer(sample),
            let info = (CMSampleBufferGetSampleAttachmentsArray(sample, createIfNecessary: false) as? [[SCStreamFrameInfo: Any]])?.first,
            info[.status] as? Int == SCFrameStatus.complete.rawValue, let at = info[.displayTime] as? UInt64
        else { return }
        var base = mach_timebase_info()
        mach_timebase_info(&base)
        CVPixelBufferLockBaseAddress(buffer, .readOnly)
        defer { CVPixelBufferUnlockBaseAddress(buffer, .readOnly) }
        let w = CVPixelBufferGetWidth(buffer), h = CVPixelBufferGetHeight(buffer), row = CVPixelBufferGetBytesPerRow(buffer)
        let px = CVPixelBufferGetBaseAddress(buffer)!.assumingMemoryBound(to: UInt8.self)
        func red(_ x: Int, _ y: Int) -> Bool { let p = px + y * row + x * 4; return p[2] > 170 && p[1] < 90 && p[0] < 90 }
        func green(_ x: Int, _ y: Int) -> Double { Double((px + y * row + x * 4)[1]) }
        // The marks, found on a coarse grid and then to the pixel.
        let left = 205 * scale, right = w - 285 * scale, top = 56 * scale
        var x0 = w, x1 = 0, y0 = h, y1 = 0
        for y in stride(from: top, to: h, by: 6) { for x in stride(from: left, to: right, by: 6) where red(x, y) {
            x0 = min(x0, x); x1 = max(x1, x); y0 = min(y0, y); y1 = max(y1, y)
        } }
        guard x1 - x0 > 20, y1 - y0 > 20 else { blank += 1; return }
        // Rows and columns through the middle of the marks.
        func run(_ from: Int, _ step: Int, _ test: (Int) -> Bool) -> Int { var i = from; while i + step >= 0 && test(i + step) { i += step }; return i }
        func find(_ range: StrideTo<Int>, _ test: (Int) -> Bool) -> Int? { range.first(where: test) }
        guard let ly = find(stride(from: top, to: h, by: 4), { red(x0, $0) }), let tx = find(stride(from: left, to: w, by: 4), { red($0, y0) })
        else { blank += 1; return }
        let cy = (run(ly, 1) { $0 < h && red(x0, $0) } + run(ly, -1) { red(x0, $0) }) / 2
        let cx = (run(tx, 1) { $0 < w && red($0, y0) } + run(tx, -1) { red($0, y0) }) / 2
        let inLeft = run(x0, 1) { red($0, cy) } + 1, inRight = run(x1, -1) { red($0, cy) }
        let inTop = run(y0, 1) { red(cx, $0) } + 1, inBottom = run(y1, -1) { red(cx, $0) }
        // Where the glass begins, between two pixels. The inactive look is a dark gray, so the bar is low.
        func edge(_ from: Int, _ step: Int, _ value: (Int) -> Double) -> Double? {
            var last = value(from)
            for i in 1..<(60 * scale) {
                let next = value(from + i * step)
                if next >= 20 {
                    let part = next > last ? (20 - last) / (next - last) : 0
                    return Double(from + i * step) - Double(step) * (1 - part)
                }
                last = next
            }
            return nil
        }
        guard let gl = edge(inLeft + 2, 1, { green($0, cy) }), let gr = edge(inRight - 3, -1, { green($0, cy) }),
            let gt = edge(inTop + 2, 1, { green(cx, $0) }), let gb = edge(inBottom - 3, -1, { green(cx, $0) })
        else { blank += 1; return }
        let gap = Double(6 * scale)
        shots.append(Shot(
            time: Double(at) * Double(base.numer) / Double(base.denom) / 1e6,
            metal: [Double(inLeft) + gap, Double(inRight) - gap, Double(inTop) + gap, Double(inBottom) - gap], glass: [gl, gr, gt, gb]))
    }
}

_ = CGMainDisplayID() // Capture needs a connection to the window server.
let pid = Int32(CommandLine.arguments[1])!, seconds = Double(CommandLine.arguments[2])!
let content = try await SCShareableContent.excludingDesktopWindows(true, onScreenWindowsOnly: true)
guard let window = content.windows.filter({ $0.owningApplication?.processID == pid }).max(by: { $0.frame.width < $1.frame.width }) else { print("no window"); exit(1) }
let scale = 2
let config = SCStreamConfiguration()
config.width = Int(window.frame.width) * scale
config.height = Int(window.frame.height) * scale
config.minimumFrameInterval = CMTime(value: 1, timescale: 240)
config.pixelFormat = kCVPixelFormatType_32BGRA
config.queueDepth = 8
config.showsCursor = false
config.ignoreShadowsSingleWindow = true
let recorder = Recorder(scale: scale)
let stream = SCStream(filter: SCContentFilter(desktopIndependentWindow: window), configuration: config, delegate: nil)
try stream.addStreamOutput(recorder, type: .screen, sampleHandlerQueue: DispatchQueue(label: "frames"))
try await stream.startCapture()
try await Task.sleep(for: .seconds(seconds))
try await stream.stopCapture()

let shots = recorder.shots
guard shots.count > 10 else { print("only \(shots.count) usable frames, \(recorder.blank) without marks"); exit(1) }
func median(_ v: [Double]) -> Double { v.sorted()[v.count / 2] }
// The edge test has a small constant offset; what matters is how the distance changes in motion.
let rest = (0..<4).map { k in median(shots.map { $0.glass[k] - $0.metal[k] }) }
var moving = 0, off = 0, worst = 0.0, errors: [Double] = [], speeds: [Double] = [], gaps: [Double] = []
for i in 1..<shots.count {
    let speed = (0..<4).map { abs(shots[i].metal[$0] - shots[i - 1].metal[$0]) }.max()!
    gaps.append(shots[i].time - shots[i - 1].time)
    if speed < 1 { continue }
    moving += 1
    let error = (0..<4).map { abs(shots[i].glass[$0] - shots[i].metal[$0] - rest[$0]) }.max()!
    errors.append(error); speeds.append(speed); worst = max(worst, error)
    if error > 2 { off += 1 }
}
errors.sort(); speeds.sort(); gaps.sort()
func at(_ v: [Double], _ p: Double) -> String { v.isEmpty ? "-" : String(format: "%.2f", v[min(v.count - 1, Int(Double(v.count) * p))]) }
print("frames \(shots.count), moving \(moving), without marks \(recorder.blank)")
print("glass against Metal, pixels: median \(at(errors, 0.5))  p95 \(at(errors, 0.95))  p99 \(at(errors, 0.99))  worst \(at(errors, 1)); more than 2 px off: \(off)")
print("speed of the edges, pixels a frame: median \(at(speeds, 0.5))  worst \(at(speeds, 1))")
print("frame interval, ms: median \(at(gaps, 0.5))  p95 \(at(gaps, 0.95))  p99 \(at(gaps, 0.99))  worst \(at(gaps, 1))")
if CommandLine.arguments.count > 3 {
    let t0 = shots[0].time
    let rows = shots.map { s in ([s.time - t0] + s.metal + s.glass).map { String(format: "%.2f", $0) }.joined(separator: ",") }
    try ("ms,metal left,right,top,bottom,glass left,right,top,bottom\n" + rows.joined(separator: "\n")).write(toFile: CommandLine.arguments[3], atomically: true, encoding: .utf8)
}
exit(0)
