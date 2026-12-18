import CoreGraphics
import Foundation
import LilCodeTranscript
@preconcurrency import Metal

struct TranscriptTexture: @unchecked Sendable {
    let texture: any MTLTexture
    let ink: UInt64?
    let lease: TranscriptStager.Lease?
}

/// Rendering is serial. A finished GPU command or a released CGImage may
/// return the last reference to a strip on a different thread.
final class TranscriptStager: @unchecked Sendable {
    fileprivate struct Storage {
        let buffer: any MTLBuffer
        let texture: any MTLTexture
    }

    final class Lease: TranscriptBitmapStorage, @unchecked Sendable {
        fileprivate let storage: Storage
        private weak var owner: TranscriptStager?

        fileprivate init(_ storage: Storage, owner: TranscriptStager) {
            self.storage = storage
            self.owner = owner
        }

        var pixels: UnsafeMutableRawBufferPointer {
            UnsafeMutableRawBufferPointer(start: storage.buffer.contents(), count: storage.buffer.length)
        }

        deinit { owner?.recycle(storage) }
    }

    private let device: any MTLDevice
    private let lock = NSLock()
    private var free = [Storage]()

    init(_ device: any MTLDevice) { self.device = device }

    private func recycle(_ storage: Storage) {
        lock.withLock {
            if free.count == 2 { free.removeFirst() }
            free.append(storage)
        }
    }

    private func specification(_ width: Int, _ height: Int) -> MTLTextureDescriptor {
        let spec = MTLTextureDescriptor.texture2DDescriptor(
            pixelFormat: .bgra8Unorm, width: width, height: height, mipmapped: false)
        spec.usage = .shaderRead
        spec.storageMode = .shared
        return spec
    }

    func acquire(width: Int, height: Int, stride: Int) -> Lease? {
        guard device.hasUnifiedMemory,
            stride.isMultiple(of: device.minimumLinearTextureAlignment(for: .bgra8Unorm))
        else { return nil }
        let prior = lock.withLock { () -> Storage? in
            guard
                let i = free.firstIndex(where: {
                    $0.texture.width == width && $0.texture.height == height && $0.buffer.length == stride * height
                })
            else { return nil }
            return free.remove(at: i)
        }
        if let prior { return Lease(prior, owner: self) }
        guard let buffer = device.makeBuffer(length: stride * height, options: .storageModeShared),
            let texture = buffer.makeTexture(
                descriptor: specification(width, height), offset: 0, bytesPerRow: stride)
        else { return nil }
        return Lease(Storage(buffer: buffer, texture: texture), owner: self)
    }

    func prepare(_ frame: TranscriptFrame, lease: Lease?) -> TranscriptTexture? {
        let width = frame.image.width
        let height = frame.image.height
        let stride = frame.image.bytesPerRow
        let line = frame.liveInk?.offsetBy(dx: 0, dy: -frame.origin).applying(
            CGAffineTransform(scaleX: frame.scale, y: frame.scale))
        func sample(_ bytes: UnsafeRawPointer) -> UInt64? {
            let pixels = UnsafeRawBufferPointer(start: bytes, count: height * stride)
            return line.flatMap {
                fingerprint(pixels, width: width, height: height, bytesPerRow: stride, line: $0)
            }
        }
        if let lease {
            return TranscriptTexture(
                texture: lease.storage.texture, ink: sample(lease.storage.buffer.contents()), lease: lease)
        }
        // Retain a portable upload when a shared linear texture isn't available.
        guard let data = frame.image.dataProvider?.data,
            CFDataGetLength(data) >= height * stride, let base = CFDataGetBytePtr(data),
            let texture = device.makeTexture(descriptor: specification(width, height))
        else { return nil }
        texture.replace(
            region: MTLRegionMake2D(0, 0, width, height), mipmapLevel: 0, withBytes: base, bytesPerRow: stride)
        return TranscriptTexture(texture: texture, ink: sample(base), lease: nil)
    }

    /// Sample the newest actual text pixels. No marker is added to the image.
    private func fingerprint(
        _ pixels: UnsafeRawBufferPointer, width: Int, height: Int, bytesPerRow: Int, line: CGRect
    ) -> UInt64? {
        let bounds = line.integral.intersection(CGRect(x: 0, y: 0, width: width, height: height))
        guard !bounds.isEmpty else { return nil }
        var hash: UInt64 = 14_695_981_039_346_656_037
        for y in stride(from: Int(bounds.minY), to: Int(bounds.maxY), by: 2) {
            let row = bytesPerRow * y
            for x in stride(from: Int(bounds.minX), to: Int(bounds.maxX), by: 2) {
                hash = (hash ^ UInt64(pixels[row + x * 4 + 1])) &* 1_099_511_628_211
            }
        }
        return hash
    }
}
