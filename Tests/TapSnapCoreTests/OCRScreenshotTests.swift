import AppKit
import CoreText
@testable import TapSnapApp
@testable import TapSnapOCR
import XCTest

final class OCRScreenshotTests: XCTestCase {
    func testFaintRowsOnDarkBackgroundKeepTheirOriginalPositions() async throws {
        let space = try XCTUnwrap(CGColorSpace(name: CGColorSpace.sRGB))
        let c = try XCTUnwrap(CGContext(data: nil, width: 720, height: 260, bitsPerComponent: 8,
                                      bytesPerRow: 0, space: space, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue))
        func gray(_ value: CGFloat) -> CGColor {
            CGColor(colorSpace: space, components: [value / 255, value / 255, value / 255, 1])!
        }
        c.setFillColor(gray(36))
        c.fill(CGRect(x: 0, y: 0, width: 720, height: 260))
        let rows = [("PingFangSC-Regular", "完成安装后，请关闭当前页面。"),
                    ("PingFangSC-Regular", "选中文字并复制到剪贴板"),
                    ("Menlo-Regular", "git.example.cn/team/src/branch/color_theme"),
                    ("Helvetica", "Meeting starts at 18:45"),
                    ("PingFangSC-Regular", "共 126 条记录，金额 587.23 元")]
        for (i, row) in rows.enumerated() {
            let line = NSAttributedString(string: row.1, attributes: [
                .init(kCTFontAttributeName as String): CTFontCreateWithName(row.0 as CFString, 12, nil),
                .init(kCTForegroundColorAttributeName as String): gray(64)
            ])
            c.textPosition = CGPoint(x: 22, y: 217 - i * 44)
            CTLineDraw(CTLineCreateWithAttributedString(line), c)
        }
        let document = try await OCRService().recognize(XCTUnwrap(c.makeImage()))
        for i in rows.indices {
            XCTAssertTrue(document.originalLines.contains {
                abs((1 - $0.normalizedBounds.midY) * 260 - CGFloat(38 + i * 44)) <= 6
            }, "Missing row \(i)")
        }
    }

    private func image(width: Int, height: Int, font: CGFloat, rows: [(Int, Int, String)]) throws -> CGImage {
        let context = try XCTUnwrap(CGContext(data: nil, width: width, height: height,
            bitsPerComponent: 8, bytesPerRow: 0, space: CGColorSpaceCreateDeviceRGB(),
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue))
        context.setFillColor(CGColor(gray: 1, alpha: 1))
        context.fill(CGRect(x: 0, y: 0, width: width, height: height))
        for (x, y, text) in rows {
            let line = NSAttributedString(string: text, attributes: [
                .font: NSFont.monospacedSystemFont(ofSize: font, weight: .regular),
                .foregroundColor: NSColor.black
            ])
            context.textPosition = CGPoint(x: x, y: height - y)
            CTLineDraw(CTLineCreateWithAttributedString(line), context)
        }
        return try XCTUnwrap(context.makeImage())
    }

    func testSmallTextOnLongCaptureRetainsRepeatedLinesAndGlobalPositions() async throws {
        let positions = [50, 896, 1796, 5300]
        let source = try image(width: 900, height: 5400, font: 12,
                               rows: positions.map { (24, $0, "Open Preferences") })
        let doc = try await OCRService().recognize(source)
        XCTAssertEqual(doc.originalLines.count, positions.count)
        for (line, y) in zip(doc.originalLines, positions) {
            XCTAssertTrue(line.text.lowercased().contains("open"))
            XCTAssertEqual((1 - line.normalizedBounds.midY) * 5400, CGFloat(y - 5), accuracy: 8)
        }
    }

    func testAddressAcrossTileEdgeIsOneWordWithBothEndsIntact() async throws {
        let url = "docs.example.org/guide/feature_notes/setup.html"
        let source = try image(width: 2560, height: 1440, font: 22, rows: [(620, 172, url)])
        let doc = try await OCRService().recognize(source)
        XCTAssertEqual(doc.originalLines.count, 1)
        let line = try XCTUnwrap(doc.originalLines.first)
        XCTAssertTrue(line.text.hasPrefix("docs.example.org/"))
        XCTAssertTrue(line.text.hasSuffix("/setup.html"))
        XCTAssertTrue(line.text.contains("_"))
        XCTAssertEqual(line.normalizedBounds.minX * 2560, 620, accuracy: 15)
    }

    func testTechnicalRetryCannotRewriteAnIdentifierOrDropURLPunctuation() {
        XCTAssertTrue(ScreenshotOCR.isTechnical("let values = server［key］"))
        XCTAssertTrue(ScreenshotOCR.isTechnical("X09-1018"))
        XCTAssertFalse(ScreenshotOCR.isTechnical("剩余 5/10 次"))
        XCTAssertFalse(ScreenshotOCR.isTechnical("A regular paragraph about apples."))
        XCTAssertFalse(ScreenshotOCR.preferLatin("X09-1O18", over: "X09-1018"))
        XCTAssertFalse(ScreenshotOCR.preferLatin("api.dev/ab", over: "api.dev/a_b"))
        XCTAssertFalse(ScreenshotOCR.preferLatin("api.dev/1?x=20", over: "api.dev/1x=21"))
        XCTAssertFalse(ScreenshotOCR.preferLatin("bad[cat]", over: "req［key］"))
        XCTAssertFalse(ScreenshotOCR.preferLatin("/Users/me/MyFiles/log.txt", over: "/Users/me/My Files/log.txt"))
        XCTAssertFalse(ScreenshotOCR.preferLatin("x09-1018", over: "X09-1018"))
        XCTAssertFalse(ScreenshotOCR.preferLatin("git.example.org/a b", over: "git.example.org/a_b"))
        XCTAssertTrue(ScreenshotOCR.preferLatin("git.example.org/feature_name", over: "git.example.org/feature_ name"))
        XCTAssertTrue(ScreenshotOCR.preferLatin("req[key]", over: "req［key］"))
    }

    func testCodePunctuationRequiresACorroboratingLiteral() {
        XCTAssertTrue(ScreenshotOCR.isTechnical("def render（items）："))
        XCTAssertTrue(ScreenshotOCR.isTechnical("flush（page）；"))
        XCTAssertTrue(ScreenshotOCR.preferLatin("flush(page);", over: "flush（page）；"))
        XCTAssertFalse(ScreenshotOCR.preferLatin("flush(pages);", over: "flush（page）；"))
        XCTAssertFalse(ScreenshotOCR.isTechnical("请填写姓名（必填）"))
        XCTAssertFalse(ScreenshotOCR.isTechnical("The queue is empty."))
    }

    func testTechnicalCandidateNeedsTheSamePathAndNumericFields() {
        let original = "https://maps.example/p2？×=37"
        XCTAssertTrue(ScreenshotOCR.isTechnical(original))
        XCTAssertFalse(ScreenshotOCR.isTechnical("长度 12×25=300"))
        XCTAssertTrue(ScreenshotOCR.preferLatin("https://maps.example/p2?x=37", over: original))
        XCTAssertFalse(ScreenshotOCR.preferLatin("https://maps.example/p2?x=31", over: original))
        XCTAssertFalse(ScreenshotOCR.preferLatin("https://maps.example/P2?x=37", over: original))
        XCTAssertTrue(ScreenshotOCR.preferLatin("files.example/path", over: "files.exam ple/path"))
        XCTAssertFalse(ScreenshotOCR.preferLatin("cdexample.org/path", over: "cd example.org/path"))
        XCTAssertTrue(ScreenshotOCR.preferLatin("rows[k].id", over: "rows[kl.id"))
        XCTAssertFalse(ScreenshotOCR.preferLatin("rows[K].id", over: "rows[kl.id"))
        XCTAssertFalse(ScreenshotOCR.preferLatin("rows[k].id", over: "rows[1l.id"))
        XCTAssertFalse(ScreenshotOCR.preferLatin("rows[k].id", over: "rows[m].id"))
    }

    func testMixedSpacingRequiresOriginalCharactersAndExistingGaps() {
        XCTAssertTrue(ScreenshotOCR.restoresSpacing("已用 6 GB", over: "已用6 GB"))
        XCTAssertTrue(ScreenshotOCR.restoresSpacing("创建于 2025-11-28 23:06", over: "创建于 2025-11-2823:06"))
        XCTAssertFalse(ScreenshotOCR.restoresSpacing("创建于 2025-11-28 23:08", over: "创建于 2025-11-2823:06"))
        XCTAssertFalse(ScreenshotOCR.restoresSpacing("订单 ID-8 237", over: "订单 ID-8237"))
        XCTAssertFalse(ScreenshotOCR.restoresSpacing("已用 6GB", over: "已用6 GB"))
        XCTAssertFalse(ScreenshotOCR.restoresSpacing("行号 O8", over: "行号08"))
        XCTAssertFalse(ScreenshotOCR.restoresSpacing("版本 3 .14", over: "版本3.14"))
    }

    func testPinCharacterPositionsRemainInSourceCoordinates() throws {
        let source = try image(width: 900, height: 2400, font: 24, rows: [(310, 1890, "docs.example.org/guide")])
        let doc = PinImageView.recognizeCharacterDocument(in: source)
        let first = try XCTUnwrap(doc.chars.first).normalizedBounds
        let last = try XCTUnwrap(doc.chars.last).normalizedBounds
        XCTAssertEqual(first.minX * 900, 310, accuracy: 15)
        XCTAssertEqual((1 - first.midY) * 2400, 1880, accuracy: 10)
        XCTAssertLessThan(first.maxX, last.minX)
    }

    func testFragmentJoinPreservesIndentationAndData() {
        XCTAssertTrue(ScreenshotOCR.preservesFragments("    letkey = table[x]", "    let key = table[x]"))
        XCTAssertFalse(ScreenshotOCR.preservesFragments("    let key = x", "let key = x"))
        XCTAssertFalse(ScreenshotOCR.preservesFragments("build/1234/data.csv", "build/123/data.csv"))
        XCTAssertFalse(ScreenshotOCR.preservesFragments("/docs/My Files", "/docs/MyFiles"))
    }

    func testEnhancedReadPreservesLegibleTextNumbersAndSeparators() {
        func accepts(_ candidate: String, over original: String, score: Float = 0.3) -> Bool {
            ScreenshotOCR.preferEnhanced(candidate, confidence: 1, over: original, originalConfidence: score)
        }
        XCTAssertFalse(accepts("Project flles", over: "Project files", score: 0.5))
        XCTAssertFalse(accepts("23.40", over: "2.340"))
        XCTAssertFalse(accepts("test.org/featureid", over: "test.org/feature_id"))
        XCTAssertFalse(accepts("test.org/color_thene", over: "test.org/co lor_theme", score: 0.5))
        XCTAssertTrue(accepts("test.org/color_theme", over: "test.org/co lor_theme", score: 0.5))
        XCTAssertFalse(accepts("curl https://test.org/a", over: "curl https://test.org/a|", score: 0.5))
        XCTAssertFalse(accepts("set -x", over: "  set -x"))
        XCTAssertTrue(accepts("正在检查网络连接", over: "正在检杳网络连接"))
    }

    func testQualityRetryLeavesSolidBackgroundAndSharpTextAlone() throws {
        let empty = try image(width: 400, height: 130, font: 18, rows: [])
        let text = try image(width: 400, height: 130, font: 18, rows: [(20, 70, "Open Settings")])
        XCTAssertNil(try XCTUnwrap(OCRImageQuality(empty, weak: true)).retry)
        XCTAssertNil(try XCTUnwrap(OCRImageQuality(text, weak: false)).retry)
    }

    func testIconGapRequiresVisibleInkAndWhitespaceBeforeAddress() throws {
        let empty = try image(width: 40, height: 26, font: 16, rows: [])
        let distant = try image(width: 40, height: 26, font: 16, rows: [(4, 19, "e")])
        let adjacent = try image(width: 40, height: 26, font: 16, rows: [(16, 19, "go")])
        XCTAssertFalse(ScreenshotOCR.hasIconGap(empty))
        XCTAssertTrue(ScreenshotOCR.hasIconGap(distant))
        XCTAssertFalse(ScreenshotOCR.hasIconGap(adjacent))
    }

    func testIsolatedURLRetryPreservesCommandsQueriesAndIdentifiers() {
        let link = "docs.example.org/guide/version_23?x=30"
        XCTAssertEqual(ScreenshotOCR.addressBody(link), link[...])
        XCTAssertNil(ScreenshotOCR.addressBody("cd " + link))
        XCTAssertNil(ScreenshotOCR.addressBody("curl " + link))
        XCTAssertNil(ScreenshotOCR.addressBody("  " + link))
        XCTAssertNil(ScreenshotOCR.addressBody("* " + link))
        XCTAssertNil(ScreenshotOCR.addressBody("/home/name/docs/notes.txt"))
        XCTAssertFalse(ScreenshotOCR.preservesAddress(link, "docs.example.org/guide/version_237x=30", confidence: 0.5))
        XCTAssertFalse(ScreenshotOCR.preservesAddress(link, "docs.example.org/guide/version_23?x=80", confidence: 0.3))
        XCTAssertFalse(ScreenshotOCR.preservesAddress("docs.example.org/api/co lor", "docs.exanple.org/api/color", confidence: 0.5))
        XCTAssertTrue(ScreenshotOCR.preservesAddress("docs.example.org/api/co lor", "docs.example.org/api/color", confidence: 0.5))
    }

    func testSmoothedChartBarsCannotExceedTheSourceCrop() {
        XCTAssertFalse(ScreenshotOCR.validSmoothedLine(height: 458, patchHeight: 366))
        XCTAssertTrue(ScreenshotOCR.validSmoothedLine(height: 29.4, patchHeight: 28))
    }
}
