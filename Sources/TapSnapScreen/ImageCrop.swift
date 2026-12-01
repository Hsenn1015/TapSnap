import CoreGraphics
import Foundation
import TapSnapCore

/// 像素级裁剪。
///
/// 屏幕坐标以磅（point）为单位，`CGImage` 以像素为单位；两者相差一个 `scale`。
/// 截图链路上几乎所有坐标换算最后都要落到这里。
public enum ImageCrop {
    /// 从底部连续数完全透明或不透明纯白的像素行；整张空白时保留原图。
    public static func blankBottomRows(in image: CGImage) -> Int {
        let stride = image.width * 4
        let tileHeight = min(image.height, max(1, 262_144 / stride))
        let space = image.colorSpace.flatMap { $0.model == .rgb ? $0 : nil } ?? CGColorSpaceCreateDeviceRGB()
        guard let context = CGContext(data: nil, width: image.width, height: tileHeight, bitsPerComponent: 8,
                                      bytesPerRow: stride, space: space,
                                      bitmapInfo: CGBitmapInfo.byteOrder32Little.rawValue | CGImageAlphaInfo.premultipliedFirst.rawValue),
              let pixels = context.data?.assumingMemoryBound(to: UInt32.self) else { return 0 }
        context.setBlendMode(.copy)
        context.interpolationQuality = .none
        var end = image.height
        while end > 0 {
            let rows = min(tileHeight, end)
            guard let tile = image.cropping(to: CGRect(x: 0, y: end - rows, width: image.width, height: rows)) else { return 0 }
            // Upper-align the final partial tile so its first row is at byte zero.
            context.draw(tile, in: CGRect(x: 0, y: tileHeight - rows, width: image.width, height: rows))
            for row in (0..<rows).reversed() {
                for x in row * image.width..<(row + 1) * image.width {
                    let argb = pixels[x]
                    if argb != UInt32.max && argb >> 24 != 0 {
                        return image.height - (end - rows + row + 1)
                    }
                }
            }
            end -= rows
        }
        return 0
    }

    /// 从整屏图里裁出 `rect`（相对于该屏幕左上角的磅坐标）。
    public static func crop(_ image: CGImage, to rect: CGRect, scale: CGFloat) -> CGImage? {
        guard scale > 0 else { return nil }

        let scaled = CGRect(
            x: (rect.minX * scale).rounded(.down),
            y: (rect.minY * scale).rounded(.down),
            width: (rect.width * scale).rounded(.down),
            height: (rect.height * scale).rounded(.down)
        )
        let bounds = CGRect(x: 0, y: 0, width: image.width, height: image.height)
        let pixelRect = scaled.intersection(bounds)

        guard !pixelRect.isEmpty else { return nil }
        return image.cropping(to: pixelRect)
    }
}
