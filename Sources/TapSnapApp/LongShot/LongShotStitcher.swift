import CoreGraphics
import Foundation
import TapSnapCore
import TapSnapStitching

/// Feeds rightward motion to the row-based stitcher as downward motion.
final class LongShotStitcher {
    let direction: LongShotDirection
    private let stitcher = FrameStitcher()
    private(set) var image: CGImage?
    private var initialSample: Data?
    private var firstChangedFrame: CGImage?
    private var latestBufferedFrame: CGImage?

    init(direction: LongShotDirection) {
        self.direction = direction
    }

    var hasFixedRegions: Bool { stitcher.hasFixedRegions }

    /// Called on the stitching queue during AX lookup. Repeated still frames must not displace
    /// the first movement, which may be the only overlap between the selection and the latest frame.
    func bufferWhileResolving(_ frame: CGImage) {
        latestBufferedFrame = frame
        guard firstChangedFrame == nil, let image else { return }
        if initialSample == nil { initialSample = Self.sample(image) }
        if let initialSample, let sample = Self.sample(frame), sample != initialSample {
            firstChangedFrame = frame
        }
    }

    private static func sample(_ frame: CGImage) -> Data? {
        let width = 64, height = 32
        guard let context = CGContext(data: nil, width: width, height: height, bitsPerComponent: 8,
                                      bytesPerRow: width, space: CGColorSpaceCreateDeviceGray(),
                                      bitmapInfo: CGImageAlphaInfo.none.rawValue), let bytes = context.data else { return nil }
        context.interpolationQuality = .none
        context.draw(frame, in: CGRect(x: 0, y: 0, width: width, height: height))
        return Data(bytes: bytes, count: width * height)
    }

    @discardableResult
    func appendBufferedFrames() throws -> CGImage? {
        guard let latest = latestBufferedFrame else { return nil }
        let first = firstChangedFrame
        firstChangedFrame = nil
        latestBufferedFrame = nil
        initialSample = nil
        let before = image
        if let first, first !== latest { _ = try? append(first) }
        do { try append(latest) } catch { if image === before { throw error } }
        return image === before ? nil : image
    }

    func setScrollingRect(_ rect: CGRect, in frame: CGImage) throws {
        let oriented = direction == .right
            ? CGRect(x: CGFloat(frame.height) - rect.maxY, y: rect.minX, width: rect.height, height: rect.width)
            : rect
        try stitcher.setScrollingRect(oriented)
    }

    /// A stationary frame updates the matching baseline without rendering a new preview.
    @discardableResult
    func append(_ frame: CGImage) throws -> CGImage? {
        let oriented: CGImage
        if direction == .right {
            guard let rotated = frame.rotated(clockwise: true) else { throw StitchingError.imageTooLarge }
            oriented = rotated
        } else {
            oriented = frame
        }
        let stitched = try stitcher.append(oriented)
        if direction == .right {
            guard stitched.height != image?.width else { return nil }
            if stitched.height == frame.width {
                image = frame
            } else {
                guard let rotated = stitched.rotated(clockwise: false) else { throw StitchingError.imageTooLarge }
                image = rotated
            }
        } else {
            guard stitched.height != image?.height else { return nil }
            image = stitched
        }
        return image
    }
}
