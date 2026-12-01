import AppKit
import TapSnapScreen
import XCTest
@testable import TapSnapApp

@MainActor
final class BottomMarginTests: XCTestCase {
    private func image(width: Int = 320, height: Int = 441, lastMark: Int?) throws -> CGImage {
        var rgba = [UInt8](repeating: 255, count: width * height * 4)
        for y in stride(from: 0, to: height, by: 2) {
            rgba.replaceSubrange(y * width * 4..<(y + 1) * width * 4, with: repeatElement(0, count: width * 4))
        }
        if let lastMark {
            let end = ((lastMark + 1) * width - 1) * 4
            rgba.replaceSubrange(end..<end + 4, with: [254, 255, 255, 255])
        }
        let data = try XCTUnwrap(CGDataProvider(data: Data(rgba) as CFData))
        return try XCTUnwrap(CGImage(width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32,
                                     bytesPerRow: width * 4, space: CGColorSpace(name: CGColorSpace.sRGB)!,
                                     bitmapInfo: .init(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue),
                                     provider: data, decode: nil, shouldInterpolate: false, intent: .defaultIntent))
    }

    func testTrailingRowsKeepFaintEdgePixelsAcrossChunksAndEntirelyBlankImages() throws {
        for row in [0, 1, 201, 237, 440] {
            XCTAssertEqual(ImageCrop.blankBottomRows(in: try image(lastMark: row)), 440 - row)
        }
        XCTAssertEqual(ImageCrop.blankBottomRows(in: try image(lastMark: nil)), 0)
    }

    func testEditorTrimsCurrentRetinaCropAndSupportsUndoRedo() throws {
        let bitmap = try image(lastMark: 121)
        let controller = EditController(environment: AppEnvironment(), image: bitmap, scale: 2, style: EditItemStyle())
        controller.toggleCrop()
        let previous = CGRect(x: 10, y: 20, width: 150, height: 150)
        controller.updateCropRect(previous)
        controller.toggleCrop()
        controller.toggleCrop()
        controller.trimBottomMargin()
        let trimmed = CGRect(x: 10, y: 20, width: 150, height: 41)
        XCTAssertEqual(controller.document.cropRect, trimmed)
        controller.perform(.undo)
        XCTAssertEqual(controller.document.cropRect, previous)
        controller.perform(.redo)
        XCTAssertEqual(controller.document.cropRect, trimmed)
    }

    func testAnnotationsOnAnOtherwiseBlankImageSurviveTrimming() throws {
        let bitmap = try image(lastMark: nil)
        let controller = EditController(environment: AppEnvironment(), image: bitmap, scale: 1, style: EditItemStyle())
        let shape = ShapeItem(kind: .rectangle, bounds: CGRect(x: 30, y: 260, width: 20, height: 20))
        controller.add(shape)
        controller.trimBottomMargin()
        let bounds = controller.document.outputPixelBounds
        XCTAssertTrue(bounds.contains(shape.bounds))
        XCTAssertLessThan(bounds.height, CGFloat(bitmap.height))
    }
}
